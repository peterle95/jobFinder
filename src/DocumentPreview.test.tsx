import { afterEach, expect, test } from 'vitest';
import { cleanup, render, screen, within } from '@testing-library/react';
import DocumentPreview from './DocumentPreview';

afterEach(cleanup);

test.each(['CV', 'cover letter'])('renders %s Markdown locally and keeps the print copy in sync without executing HTML or fetching images', label => {
  const markdown = `# Alex Mölzer
**Engineer** · *Berlin*  
[Portfolio](https://example.com) · <alex@example.com>

## Experience
1. Built **accessible** interfaces.
2. Used \`TypeScript\`.

| Skill | Experience |
| --- | --- |
| React | 3 years |

![Photo](https://tracker.example/pixel.png)
<img src="https://tracker.example/raw.png" onerror="alert(1)">
<script>alert(1)</script>
[Unsafe](javascript:alert%281%29)
[Local](file:///C:/secret.txt)
[Relative](/settings)
`;
  const view = render(<DocumentPreview markdown={markdown} label={label} printable />);
  const preview = within(screen.getByRole('region', { name: `${label} page preview` }));
  expect(preview.getByRole('heading', { level: 1 }).textContent).toBe('Alex Mölzer');
  expect(preview.getByText('Engineer').tagName).toBe('STRONG');
  expect(preview.getByText('Berlin').tagName).toBe('EM');
  expect(preview.getAllByRole('listitem')).toHaveLength(2);
  expect(preview.getByRole('cell', { name: 'React' })).toBeTruthy();
  expect(preview.getByRole('link', { name: 'Portfolio' }).getAttribute('href')).toBe('https://example.com');
  expect(preview.getByRole('link', { name: 'alex@example.com' }).getAttribute('href')).toBe('mailto:alex@example.com');
  expect(preview.getAllByRole('link')).toHaveLength(2);
  expect(document.querySelector('img, script, iframe')).toBeNull();
  expect(document.querySelector('.document-paper br')).toBeTruthy();
  expect(document.querySelector('.document-print-sheet')?.parentElement).toBe(document.body);
  expect(document.querySelector('.document-print-sheet .document-paper')?.innerHTML).toBe(document.querySelector('.document-preview .document-paper')?.innerHTML);

  view.rerender(<DocumentPreview markdown="# Unsaved edit" label={label} printable />);
  expect(document.querySelector('.document-print-sheet')?.textContent).toBe('Unsaved edit');
  view.rerender(<DocumentPreview markdown="# Unsaved edit" label={label} printable={false} />);
  expect(document.querySelector('.document-print-sheet')).toBeNull();
  expect(preview.getByRole('heading', { level: 1 }).textContent).toBe('Unsaved edit');
  view.unmount();
  expect(document.querySelector('.document-print-sheet')).toBeNull();
});
