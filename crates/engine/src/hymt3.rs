//! Hy-MT3 1.8B on the graphics card, through llama.cpp and Vulkan.
//!
//! The card is fast only when it works on many texts at once, so [`Worker::run`] keeps up to [`SLOTS`] of them
//! going and puts a new one in as soon as one is finished.

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;

use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::token::LlamaToken;
use llama_cpp_2::{
    LlamaBackendDevice, LlamaBackendDeviceType, LogOptions, list_llama_ggml_backend_devices,
    send_logs_to_tracing,
};

use crate::{Attempt, Engine, EngineError, LOOK, Model, Watch};

/// Texts translated at the same time.
const SLOTS: usize = 20;
/// Tokens the card holds for all of them together, prompts and answers.
const CONTEXT: usize = 8192;
/// Tokens of prompt handed over in one step.
const BATCH: usize = 512;
/// The model, its context and some room to work.
const GPU_MEMORY_MB: u64 = 2400;

/// The chat format written in the model file.
const BEFORE: &str = "<｜hy_begin▁of▁sentence｜><｜hy_User｜>";
const AFTER: &str = "<｜hy_Assistant｜>";
/// The wording the model's authors recommend, and the form of address: without it "tú" and "usted" get mixed.
const INSTRUCTION: &str = "Translate the following text into Spanish, addressing the reader formally as \"usted\". \
     Note that you should **only output the translated result without any additional explanation**:\n\n";

/// Said first when the first answer had a mistake in it.
const CAREFUL: &str = "Be careful with every \"not\", \"no\" and \"without\", and with every number: the translation must say exactly the same. ";

type Answers = Result<Vec<Option<String>>, EngineError>;

struct Job {
    texts: Vec<String>,
    attempt: Attempt,
    stop: Arc<AtomicBool>,
    reply: Sender<News>,
}

enum News {
    /// The part of the work that is done.
    Done(f32),
    Finished(Answers),
}

/// The model lives on a thread of its own, which owns everything that belongs to the card.
pub struct HyMt3 {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
    device: String,
}

fn failed(e: impl std::fmt::Display) -> EngineError {
    EngineError::Failed(e.to_string())
}

fn backend() -> Result<&'static LlamaBackend, EngineError> {
    static BACKEND: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();
    BACKEND
        .get_or_init(|| {
            let quiet = std::env::var_os("PDF_TRANSLATOR_LOG").is_none();
            if quiet {
                // Before the start, which already writes about the cards it finds.
                send_logs_to_tracing(LogOptions::default().with_logs_enabled(false));
            }
            let mut backend = LlamaBackend::init().map_err(|e| e.to_string())?;
            if quiet {
                backend.void_logs();
            }
            Ok(backend)
        })
        .as_ref()
        .map_err(failed)
}

/// Whether the graphics driver brought Vulkan. Windows programs here load it late, so that OPUS also works
/// without it, and using it when it is missing would end the program.
fn has_vulkan() -> bool {
    #[cfg(windows)]
    {
        // SAFETY: this is the system's Vulkan loader, whose start-up code has no conditions.
        unsafe { libloading::Library::new("vulkan-1.dll") }.is_ok()
    }
    #[cfg(not(windows))]
    true
}

/// The card with the most free memory; a separate card goes before one that is part of the processor.
fn choose_gpu(devices: Vec<LlamaBackendDevice>) -> Result<LlamaBackendDevice, EngineError> {
    let gpu = devices
        .into_iter()
        .filter(|d| {
            matches!(
                d.device_type,
                LlamaBackendDeviceType::Gpu | LlamaBackendDeviceType::IntegratedGpu
            )
        })
        .max_by_key(|d| (d.device_type == LlamaBackendDeviceType::Gpu, d.memory_free))
        .ok_or(EngineError::NoGpu)?;
    let free_mb = gpu.memory_free as u64 / (1024 * 1024);
    if free_mb < GPU_MEMORY_MB {
        return Err(EngineError::NotEnoughGpuMemory {
            free_mb,
            needed_mb: GPU_MEMORY_MB,
        });
    }
    Ok(gpu)
}

impl HyMt3 {
    pub fn load(dir: &Path) -> Result<Self, EngineError> {
        let path = dir.join(Model::HyMt3.files()[0].name);
        if !has_vulkan() {
            return Err(EngineError::NoGpu);
        }
        let gpu = choose_gpu({
            backend()?;
            list_llama_ggml_backend_devices()
        })?;
        let device = gpu.description.clone();
        let (jobs, inbox) = channel();
        let (ready, loaded) = channel();
        let thread = std::thread::Builder::new()
            .name("hy-mt3".into())
            .spawn(move || serve(path, gpu.index, &ready, &inbox))
            .map_err(failed)?;
        loaded
            .recv()
            .map_err(|_| failed("it could not be loaded"))??;
        Ok(HyMt3 {
            jobs: Some(jobs),
            thread: Some(thread),
            device,
        })
    }
}

impl Drop for HyMt3 {
    fn drop(&mut self) {
        // Without a sender the thread's loop ends, and the card's memory is given back.
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Engine for HyMt3 {
    fn model(&self) -> Model {
        Model::HyMt3
    }

    fn device(&self) -> String {
        self.device.clone()
    }

    fn keeps_tags(&self) -> bool {
        true
    }

    fn batch_size(&self) -> usize {
        SLOTS * 4
    }

    fn translate(&self, texts: &[String], attempt: Attempt, watch: Watch<'_>) -> Answers {
        let (reply, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let gone = || failed("its thread ended");
        self.jobs
            .as_ref()
            .ok_or_else(gone)?
            .send(Job {
                texts: texts.to_vec(),
                attempt,
                stop: stop.clone(),
                reply,
            })
            .map_err(|_| gone())?;
        let mut done = 0.0;
        loop {
            match news.recv_timeout(LOOK) {
                Ok(News::Finished(answers)) => return answers,
                Ok(News::Done(part)) => done = part,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(gone()),
            }
            if !watch(done) {
                stop.store(true, Ordering::Relaxed);
            }
        }
    }
}

fn serve(
    path: PathBuf,
    gpu: usize,
    ready: &Sender<Result<(), EngineError>>,
    inbox: &Receiver<Job>,
) {
    let loaded = (|| {
        let params = LlamaModelParams::default()
            .with_devices(&[gpu])
            .map_err(failed)?
            .with_n_gpu_layers(999);
        LlamaModel::load_from_file(backend()?, &path, &params).map_err(failed)
    })();
    let model = match loaded {
        Ok(model) => model,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(CONTEXT as u32))
        .with_n_batch(BATCH as u32)
        .with_n_seq_max(SLOTS as u32)
        .with_kv_unified(true);
    let context = backend().and_then(|b| model.new_context(b, params).map_err(failed));
    let mut worker = match context {
        Ok(context) => Worker {
            model: &model,
            context,
        },
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    if ready.send(Ok(())).is_err() {
        return;
    }
    while let Ok(job) = inbox.recv() {
        let answers = worker.run(&job);
        let _ = job.reply.send(News::Finished(answers));
    }
}

struct Worker<'m> {
    model: &'m LlamaModel,
    context: LlamaContext<'m>,
}

/// A text waiting for its turn.
struct Waiting {
    text: usize,
    prompt: Vec<LlamaToken>,
    /// The longest answer allowed. Running into it means the model got lost.
    longest: usize,
}

/// A text being translated.
struct Running {
    text: usize,
    /// Prompt tokens not handed over yet.
    prompt: VecDeque<LlamaToken>,
    /// Tokens the card has for this text.
    position: i32,
    answer: Vec<u8>,
    written: usize,
    longest: usize,
    /// Room set aside in the context.
    room: usize,
    sampler: LlamaSampler,
    /// The token chosen last, to hand over next.
    next: Option<LlamaToken>,
    /// Where in the current batch this text's next token can be read.
    output: Option<i32>,
}

fn sampler(attempt: Attempt, text: usize) -> LlamaSampler {
    match attempt {
        // Always the likeliest token, so the same PDF gives the same translation.
        Attempt::First => LlamaSampler::greedy(),
        // The values the model's authors recommend, with a fixed seed.
        Attempt::Again => LlamaSampler::chain_simple([
            LlamaSampler::top_k(20),
            LlamaSampler::top_p(0.6, 1),
            LlamaSampler::temp(0.7),
            LlamaSampler::dist(1 + text as u32),
        ]),
    }
}

impl Worker<'_> {
    fn prompt(&self, text: &str, attempt: Attempt) -> Vec<LlamaToken> {
        let first = match attempt {
            Attempt::First => "",
            Attempt::Again => CAREFUL,
        };
        let vocab = self.model.vocab();
        let mut tokens = vocab.tokenize(
            format!("{BEFORE}{first}{INSTRUCTION}").as_bytes(),
            false,
            true,
        );
        // The text of a PDF is never read as control tokens.
        tokens.extend(vocab.tokenize(text.as_bytes(), false, false));
        tokens.extend(vocab.tokenize(AFTER.as_bytes(), false, true));
        tokens
    }

    fn run(&mut self, job: &Job) -> Answers {
        let texts = &job.texts;
        let whole: usize = texts.iter().map(String::len).sum();
        let mut done = 0;
        self.context.clear_kv_cache();
        let mut answers: Vec<Option<String>> = vec![None; texts.len()];
        let mut waiting: VecDeque<Waiting> = VecDeque::new();
        for (i, text) in texts.iter().enumerate() {
            if text.trim().is_empty() {
                answers[i] = Some(String::new());
                continue;
            }
            let prompt = self.prompt(text, job.attempt);
            let longest = prompt.len() * 2 + 32;
            // One that cannot fit even alone keeps `None`.
            if prompt.len() + longest <= CONTEXT {
                waiting.push_back(Waiting {
                    text: i,
                    prompt,
                    longest,
                });
            }
        }
        let vocab = self.model.vocab();
        let mut slots: Vec<Option<Running>> = (0..SLOTS).map(|_| None).collect();
        let mut room = CONTEXT;
        let mut batch = LlamaBatch::new(BATCH, 1);
        loop {
            if job.stop.load(Ordering::Relaxed) {
                return Ok(answers);
            }
            for slot in &mut slots {
                if slot.is_some() {
                    continue;
                }
                let Some(at) = waiting
                    .iter()
                    .position(|w| w.prompt.len() + w.longest <= room)
                else {
                    break;
                };
                let Some(w) = waiting.remove(at) else { break };
                let needs = w.prompt.len() + w.longest;
                room -= needs;
                *slot = Some(Running {
                    text: w.text,
                    prompt: w.prompt.into(),
                    position: 0,
                    answer: Vec::new(),
                    written: 0,
                    longest: w.longest,
                    room: needs,
                    sampler: sampler(job.attempt, w.text),
                    next: None,
                    output: None,
                });
            }

            batch.clear();
            // First one token for each text being written, then prompts in the space that is left.
            for (id, slot) in slots.iter_mut().enumerate() {
                let Some(r) = slot else { continue };
                r.output = None;
                if let Some(token) = r.next.take() {
                    r.output = Some(batch.n_tokens());
                    batch
                        .add(token, r.position, &[id as i32], true)
                        .map_err(failed)?;
                    r.position += 1;
                }
            }
            for (id, slot) in slots.iter_mut().enumerate() {
                let Some(r) = slot else { continue };
                while (batch.n_tokens() as usize) < BATCH
                    && let Some(token) = r.prompt.pop_front()
                {
                    let last = r.prompt.is_empty();
                    if last {
                        r.output = Some(batch.n_tokens());
                    }
                    batch
                        .add(token, r.position, &[id as i32], last)
                        .map_err(failed)?;
                    r.position += 1;
                }
            }
            if batch.n_tokens() == 0 {
                return Ok(answers);
            }
            self.context.decode(&mut batch).map_err(failed)?;

            for (id, slot) in slots.iter_mut().enumerate() {
                let Some(r) = slot else { continue };
                let Some(output) = r.output else { continue };
                let token = r.sampler.sample(&self.context, output);
                let ended = vocab.is_eog(token);
                if !ended {
                    r.answer.extend(vocab.token_to_piece(token, false, None));
                    r.written += 1;
                    r.next = Some(token);
                }
                if ended || r.written >= r.longest {
                    if ended {
                        let text = String::from_utf8_lossy(&r.answer).trim().to_owned();
                        answers[r.text] = Some(text).filter(|t| !t.is_empty());
                    }
                    done += texts[r.text].len();
                    let _ = job.reply.send(News::Done(done as f32 / whole as f32));
                    room += r.room;
                    self.context
                        .clear_kv_cache_seq(Some(id as u32), None, None)
                        .map_err(failed)?;
                    *slot = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(
        name: &str,
        device_type: LlamaBackendDeviceType,
        free_mb: usize,
    ) -> LlamaBackendDevice {
        LlamaBackendDevice {
            index: 0,
            name: name.into(),
            description: name.into(),
            backend: "Vulkan".into(),
            memory_total: free_mb * 1024 * 1024,
            memory_free: free_mb * 1024 * 1024,
            device_type,
        }
    }

    #[test]
    fn a_separate_card_is_preferred() {
        use LlamaBackendDeviceType::{Cpu, Gpu, IntegratedGpu};
        let chosen = choose_gpu(vec![
            device("cpu", Cpu, 64_000),
            device("inside", IntegratedGpu, 16_000),
            device("card", Gpu, 7_000),
        ]);
        assert_eq!(chosen.unwrap().name, "card");
    }

    #[test]
    fn a_computer_that_is_not_enough_is_told_what_to_do() {
        use LlamaBackendDeviceType::{Cpu, Gpu};
        let none = choose_gpu(vec![device("cpu", Cpu, 64_000)]).unwrap_err();
        assert!(matches!(none, EngineError::NoGpu) && none.to_string().contains("OPUS"));
        let small = choose_gpu(vec![device("card", Gpu, 1_000)]).unwrap_err();
        assert!(small.to_string().contains("1000 MB") && small.to_string().contains("OPUS"));
    }
}
