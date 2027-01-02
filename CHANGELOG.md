# Changelog

Versions are written as `X.Y.Z`: `X` is a big change that is not compatible with earlier versions, `Y` adds features, and `Z` fixes problems.

## 0.1.0

The first version you can use: a terminal app that translates English PDFs into Spanish.

### Added

**Terminal app**

- The `pdf-translator translate` command, which creates a new PDF and never changes the original.
- Choice of model: Hy-MT3 or OPUS-MT. If you don't name one, the app uses the one you have downloaded or asks you.
- Choice of pages. The other pages stay in English.
- Choice of name and folder for the new PDF. By default it is saved next to the original, with `-es` added to its name. An existing file is never replaced.
- Progress on screen, with the estimated time left.
- Clear messages for files that are not PDFs, PDFs with a password, scanned PDFs and pages that don't exist. The PDF is checked before any model is downloaded.

**Models**

- The `pdf-translator models` command, to show, download and remove the models.
- The app asks before it downloads a missing model, and checks that there is enough space on the disk.
- Choice of folder for the models.
- OPUS-MT also works on computers without Vulkan.

**Long documents**

- Stop with `Ctrl+C` and continue later: run the same command again and the finished part is not translated twice.
- Unfinished translations are deleted when the PDF is done, or after 30 days.

**Translation quality**

- Paragraphs that continue in the next column or on the next page are translated as one text.
- Labels split over several lines, as in narrow table cells, are translated as one text.
- Paragraphs in justified columns are recognised better and stay in one piece.
- OPUS-MT keeps commands, links and e-mail addresses as they are.
- Each translation is checked for changed links and missing negations, as well as missing numbers. If something is wrong, the model is asked again.
- A final report lists the pages with text that stayed in English, and the pages with translations you should check.
