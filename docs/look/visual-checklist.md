# Visual checklist (P5 look, PFL9)

For a human reviewer. No screenshots are stored in the repository. Run the app in a browser and tick each item.
Automated coverage is named in brackets where it exists.

## Reduced motion

- [ ] With the OS setting "reduce motion" on and the appearance setting off, the fork banner and message actions do not fade (`--motion` is `0s`). [reduced_motion.rs]
- [ ] With the appearance setting "reduced motion" on and the OS setting off, the same elements do not fade. [reduced_motion.rs]
- [ ] With both off, the fade runs at the theme's `--motion` value.

## Text size

- [ ] Small (90%), Medium (100%) and Large (115%) change the size of the whole interface, not only the transcript. [text_scale.rs]
- [ ] The text-size select is keyboard operable and its label is read by a screen reader.

## Focus

- [ ] Tab through the sidebar, composer, settings and the question dialog: every button, input and select shows a visible outline.
- [ ] The focus outline is readable in every theme (3:1 against the page and the surface). [focus_ring.rs, theme_css.rs]
- [ ] Focus is not hidden by `overflow: hidden` on the transcript or the left column.

## Themes

- [ ] Each of the 14 themes (light, dark, 12 named) shows body text legibly. [theme_css.rs]
- [ ] `system` follows the browser colour scheme and switches when the scheme changes.
- [ ] No theme shows a colour-only signal without text: the badges and banners carry a word.

## Right-to-left

- [ ] With locale `ar`, the sidebar sits on the right, text aligns to the start, and the composer buttons keep their order. [rtl_lint.rs]
- [ ] No text is cut off in the Arabic layout at 130% text size.

## Zoom and reflow

- [ ] At 200% browser zoom the layout reflows to one column without horizontal scrolling of the chat text.
