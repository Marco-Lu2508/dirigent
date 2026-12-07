# Office documents and PDF preview

Dirigent shows previews of DOCX, XLSX, PPTX and PDF files next to the conversation, so you can check a document
without opening another program (feature DOC-01 in [FEATURES.md](../FEATURES.md)). A preview is an approximation of the
file. The interface says so next to every preview.

## What a preview shows

- **DOCX:** the text of the document, paragraph by paragraph.
- **XLSX:** the text cells of each sheet. Numbers and formulas are not shown.
- **PPTX:** the text of each slide, in slide order.
- **PDF:** the extracted text and, when a converter is installed, rendered page images (see below).

Complex layouts are not reproduced: tables that span pages, text boxes, charts, embedded images in DOCX and custom
fonts are left out or flattened. Use the original file when the layout matters.

## Macros and safety

A document that contains macros is marked as containing macros. Dirigent never runs macros, scripts or embedded code,
and it never shows macro source. A preview does not fetch anything from the network, and the document is read from
memory; nothing is written to disk except the temporary work folder of a PDF converter, which is removed afterwards.

## PDF converters

PDF previews use the `pdftotext` and `pdftoppm` tools from poppler. Dirigent looks for them in the directories of the
server's `PATH` but runs them with a fixed `PATH` of `/usr/bin:/bin`, so install them in one of those folders:

- Debian or Ubuntu: `sudo apt install poppler-utils`
- Fedora: `sudo dnf install poppler-utils`

If neither tool is found, PDF previews are unavailable and the interface hides them. DOCX, XLSX and PPTX previews work
without poppler. Whether the Docker image ships poppler is not decided yet.

## Limits

A document that exceeds a limit is refused with an error. Nothing is shown partially.

| Limit | Value |
|---|---|
| Input file | 50 MB |
| Preview text | 256 MB |
| Entries in one DOCX, XLSX or PPTX archive | 1,000 |
| Uncompressed size of one XML part | 64 MB |
| Declared uncompressed total of one archive | 256 MB |
| Compression ratio of one entry (checked above 1 MB) | 200 |
| XML nesting depth | 64 |
| PDF pages read or rendered | 200 |
| Time limit of one PDF converter run | 20 s |

## Budget

Dirigent keeps the preview within these budgets, measured with `cargo run -p dirigent-bench -- docs_preview` on the
reference machine of [ARCHITECTURE.md](../ARCHITECTURE.md) section 7:

- Preview of a 10 MB DOCX: wall time under 2 s and RSS under 150 MB.

The RSS figure is the memory of the process that runs the preview. DOCX previews run inside the server process, so no
child process is measured for DOCX. The test `docs_budget` checks that these numbers match the case's limits.
