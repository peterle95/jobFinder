# jobFinder · glass refresh

The supplied screenshots define the product content and light-blue character. The selected Glassmorphism plugin is installed, but the runtime reports no active design system and its local documentation could not be read. The available Modern minimal direction supplies the exact foundation tokens below; the requested glass treatment supplies the translucent surfaces and optical depth.

```css
:root {
  --bg:      oklch(99% 0.002 240);
  --surface: oklch(100% 0 0);
  --fg:      oklch(18% 0.012 250);
  --muted:   oklch(54% 0.012 250);
  --border:  oklch(92% 0.005 250);
  --accent:  oklch(58% 0.18 255);
  --font-display: -apple-system, BlinkMacSystemFont, 'SF Pro Display', system-ui, sans-serif;
  --font-body:    -apple-system, BlinkMacSystemFont, 'SF Pro Text', system-ui, sans-serif;
  --font-mono: ui-monospace, SFMono-Regular, Consolas, monospace;
}
```

- One atmospheric blue/cyan light field behind the interface; no gradients inside individual cards.
- Frosted white surfaces, 24–28px backdrop blur, bright inset edges, restrained cool shadows. Readable opaque fallback when blur is unavailable.
- Dark opaque text, compact uppercase metadata, tabular score numerals. Utilitarian interface uses system typography throughout.
- 24px outer-panel radius, 12px controls, 8px spacing rhythm. Requirement rows are separated by spacing and hairlines rather than decorative cards.
- Blue is reserved for the main action or selected navigation. Green and amber are semantic result states with dark text.

## Scope and content fidelity
Four HTML screens map to the four screenshots. The example score (56), run (181), weights, verdicts, and excerpts are transcribed from those references. No unseen requirement or source evidence is invented. The screenshots show 12 distinct requirement texts of 13 total; the prototype labels that limit. Local answer controls save review selections but do not claim to rerun an evaluator or change the supplied score. The start screen routes to the supplied example after text is entered and explicitly identifies that behavior as a preview.
