[![PDF Translator](images/banner.svg)](https://github.com/J21525/PDF-Translator)


<div align="center">
<p> Translate your PDF files into the languages available by word, sentence and context. </p>
<h3> Fast, Secure, Open Source, and also a Rust app  </h3>
</div>


<div align="center">
  <a href="https://github.com/J21525/PDF-Translator">
    <img src="images/logo.svg" alt="PDF Translator" width="160">
  </a>
  <h1>PDF Translator</h1>
  <p> An app for translating different PDF files into other languages, powered by Rust and your GPU </p>

</div>

# About

PDF Translator reads a PDF file and translates its content into another language. It has three priorities: speed, reliability and quality.

## Goals

<table align="center">
  <tr>
    <td align="center" valign="top" width="270">
      <img src="images/features/speed.svg" width="96" alt="">
      <h3>Speed</h3>
      <p>Short waits, even on long documents</p>
    </td>
    <td align="center" valign="top" width="270">
      <img src="images/features/reliability.svg" width="96" alt="">
      <h3>Reliability</h3>
      <p>Results you can trust and verify</p>
    </td>
    <td align="center" valign="top" width="270">
      <img src="images/features/quality.svg" width="96" alt="">
      <h3>Quality</h3>
      <p>Natural translations</p>
    </td>
  </tr>
</table>

## Version

**V 0.1.0:** A terminal and functional program. 
- Read the translation before you rely on it. Both models make mistakes, and some change the meaning.
- Scanned PDFs and other languages are not supported yet.
- The line under a link can stay where it was in the original, away from the translated link.

## Models

Choose the translation model:

[![Hy-MT3 1.8B](https://img.shields.io/badge/Hugging%20Face-Hy--MT3%201.8B-ff9d00?logo=huggingface&logoColor=white)](https://huggingface.co/tencent/Hy-MT3-1.8B)

* Translations that read more naturally 
* A graphics card with Vulkan and about 2.4 GB of free memory
* 1.35 GB of disk space
* Keeps bold and italics inside a paragraph

[![OPUS-MT Small](https://img.shields.io/badge/GitHub-OPUS--MT%20Small-181717?logo=github&logoColor=white)](https://github.com/Helsinki-NLP/Opus-MT)

* Modest computers
* The processor
* 83 MB of disk space
* Loses bold and italics inside a paragraph

Not supported yet: scanned PDFs and other languages. OPUS-MT does not keep bold and italics inside a paragraph.

The code and models this project builds on are listed in <a href="THIRD_PARTY.md"><img src="https://img.shields.io/badge/Licenses-Third--party%20notices-3da639?logo=opensourceinitiative&logoColor=white" alt="Third-party notices" align="absmiddle"></a>.

# Installation and use

## Deployment

Version 0.1.0 is built from its source code, on 64-bit Windows 10 or 11. The first build can take half an hour or more.

**1. Install the tools** 

Open PowerShell and run:

```powershell
winget install --id Git.Git -e
winget install --id Rustlang.Rustup -e
winget install --id Kitware.CMake -e
winget install --id Ninja-build.Ninja -e
winget install --id LLVM.LLVM -e
winget install --id Microsoft.NuGet -e
winget install --id KhronosGroup.VulkanSDK -e
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

**2. Close PowerShell and open it again**

_This will load the installed tools._

**3. Download the code and build it** 

_Some of the files have very long names,_ so use a short folder such as `C:\src`:

```powershell
mkdir C:\src
cd C:\src
git clone https://github.com/J21525/PDF-Translator.git
cd PDF-Translator
cargo install --locked --path crates/cli
```

**4. Check that it works:**

```powershell
pdf-translator --version
```

You can delete the folder `C:\src\PDF-Translator\target` afterwards. It holds several GB that are only needed to build.

## Usage

For this example, we will translate a PDF named "book.pdf". Translate the file:

```powershell
pdf-translator translate book.pdf
```

The first time, it asks which model you want and whether to download it. The translation is saved as `book-es.pdf`, next to the original.

_**More configurations:**_

```powershell
# Choosing the model
pdf-translator translate book.pdf --model opus

# Choosing the name of the output PDF
pdf-translator translate book.pdf --output "Translated Book.pdf"

# Translate some pages only. The others stay as in the original.
pdf-translator translate book.pdf --pages 1-5,8
```

| Option | Purpose |
|---|---|
| `-m`, `--model` | Use `hy-mt3` or `opus` |
| `-o`, `--output` | Name of the new PDF. _A file that exists is never replaced_ |
| `-p`, `--pages` | Pages to translate, such as `1-2,5,9` |
| `-y`, `--yes` | Download the model without asking |
| `--models-dir` | Put the models in another folder |

**Stop and continue.** Press `Ctrl+C` to stop. Run the same command again and it goes on from there. The finished part is kept in `%LOCALAPPDATA%\PDF Translator\unfinished` (it's used like a temporary file and is deleted when the PDF is done, or the next time you translate something after 30 days).

**Problems.** At the end, the command lists the pages with text that stayed in English, and the pages you should check because a number, a link or a "not" may be wrong.

**Manage the models:**

```powershell
pdf-translator models # show which ones are downloaded
pdf-translator models download hy-mt3
pdf-translator models remove hy-mt3
```

### Common errors

| Message | What to do |
|---|---|
| `no suitable graphics card was found` | Use `--model opus` |
| `the graphics card has ... MB of free memory` | Close other programs or use `--model opus` |
| `there is no text to translate` | The pages are probably scanned pictures, which are not supported yet |
| `the PDF is protected with a password` | Save a copy without the password |
| `already exists` | Delete the old translation or choose another name with `--output` |


## How it will work in future versions

1. Choose a PDF file.
2. Select the language you want.
3. Get the translated document.

# Contributors

<a href="https://github.com/J21525"><img src="https://avatars.githubusercontent.com/u/201655300?v=4?size=96" width="44" height="44" alt="@J21525" title="@J21525"></a> <a href="https://github.com/claude"><img src="https://avatars.githubusercontent.com/u/81847?v=4?size=96" width="44" height="44" alt="@Claude" title="@Claude"></a>

Ideas and bug reports are welcome. Please <a href="https://github.com/J21525/PDF-Translator/issues"> <img src="https://img.shields.io/badge/GitHub-Open%20an%20issue-d73a4a?logo=github&logoColor=white" alt="Open an issue" align="absmiddle"></a> and describe what you need or what went wrong.