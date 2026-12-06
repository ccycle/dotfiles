---
name: summary
description: Distill what a web page, pasted text, or local document actually claims, separating signal from AI slop and SEO filler, and deliver a verifiable HTML report with hypertext citations. Use when the user asks to summarize, de-slop, or extract claims from an article, URL, document, or pasted text.
---

# Summary

Web articles and documents increasingly bury a small core claim under SEO preambles, promotional framing, and AI-generated filler.
This skill extracts what a source actually claims, pairs each claim with the evidence the source provides, and outputs a single HTML page where every point can be verified in one click.

## 1. Read the source and strip noise

- Web URLs: fetch and read the actual page; never summarize from a search snippet alone.
- Local files: read directly; for long PDFs, use [pdf-on-demand](../pdf-on-demand/SKILL.md) instead of dumping the whole document.
- Pasted text: work from the exact text provided.

Classify the source type before summarizing: primary reporting or official documentation, engineering write-up or tutorial, opinion or commentary, or promotional or AI-generated aggregation.
Strip navigation, ads, generic openings, hype vocabulary, and repetitive recaps.

## 2. Extract claims, evidence, and gaps

Do not fact-check outbound links unless the user explicitly asks for external verification.
Focus on what _this_ source claims and what _this_ source offers as support:

- Core thesis: state the source's main conclusion in one or two sentences.
- Claims and evidence: list each concrete claim alongside the exact support given in the source (measurements, benchmarks, primary quotes, reproducible steps, or "no evidence provided").
- Omissions and slop signals: note missing baselines, unknown sample sizes, undisclosed sponsorship, circular reasoning, or a high filler-to-substance ratio.
- Outbound references: distinguish links to the source's own text from external links cited by the source, and mark unchecked external links `[unverified]`.

## 3. Build verifiable hypertext citations

Every summarized claim must carry a numbered citation (`[1]`, `[2]`) that lets the reader verify the exact wording.

Use a two-layer hypertext structure in the HTML report:

1. In-page anchor (`#quote-n`): clicking `[n]` in the summary or table jumps to entry `n` in the report's Original Excerpts section.
2. Direct source link inside each Original Excerpts entry, next to the verbatim quote in the source's original language:
   - Web URLs: build a Text Fragment URL (`#:~:text=...`) from the verbatim passage using `~/.agents/skills/research/scripts/check-citations link` (see [research](../research/SKILL.md)).
     If `check-citations` cannot extract the page (for example, bot walls or JavaScript-rendered content), link to the base URL and note that the Text Fragment could not be generated.
   - Local files: link with line numbers (`file:///abs/path#L10-L20`).
   - Pasted text: rely on the `#quote-n` anchor and verbatim excerpt.

Never paraphrase a quote inside the Original Excerpts section, and never alter a passage to make a Text Fragment match.

## 4. Render and publish as an HTML report

Follow [html-report](../html-report/SKILL.md) for self-contained single-file HTML, responsive phone-friendly layout, light and dark themes via `prefers-color-scheme`, and publishing (`scripts/publish.sh`, Artifact, or file path).

Write the report body in plain, direct prose without AI filler:

- Japanese reports: follow [japanese-writing](../japanese-writing/SKILL.md) in document register (である/する調).
- English reports: follow [unslop](../unslop/SKILL.md).

Structure the HTML page in this order:

1. `<title>` naming the topic in a few words, with the first line repeating the one-to-two-sentence core thesis.
2. Source metadata bar: source link or name, source type classification, and verification scope (source-internal only, or external links checked).
3. Claims and Evidence table: columns for Claim, Evidence in source, Gaps or notes, and Citation (`[n]` linking to `#quote-n`).
4. Omissions and Slop Signals: concise list of what was stripped or left unsupported.
5. Original Excerpts: numbered list (`id="quote-n"`) holding the verbatim quote, a direct Text Fragment or file-line link (`target="_blank" rel="noopener"` for web links), and any outbound links from that passage marked `[unverified]` when not checked.

In chat, reply only with the one-to-two-sentence conclusion and the published HTML URL or file path.
