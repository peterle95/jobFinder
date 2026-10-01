import { afterEach, expect, test } from 'vitest';
import { cleanup, render, screen, within } from '@testing-library/react';
import CvPreview, { structureWarnings } from './CvPreview';

afterEach(cleanup);

test('structural checks accept escaped dates and detect removed or duplicate cover-letter evidence', () => {
  expect(structureWarnings('Alex\n\n## Professional Experience\n\n2020\\-01 – 2022\\-12', 'cv')).toEqual([]);
  const paragraphs = ['Dear Hiring Team,', 'I am applying for Engineer at Acme.', 'I implemented tests.', 'I maintained APIs.', 'Thank you for considering my application.', 'Kind regards,', 'Alex'];
  expect(structureWarnings(paragraphs.join('\n\n'), 'cover_letter')).toEqual([]);
  expect(structureWarnings(paragraphs.filter((_, i) => i !== 2).join('\n\n'), 'cover_letter')).toHaveLength(1);
  paragraphs[3] = paragraphs[2];
  expect(structureWarnings(paragraphs.join('\n\n'), 'cover_letter')).toHaveLength(1);
});

test('renders CV Markdown locally and keeps the print copy in sync without executing HTML or fetching images', () => {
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
  const view = render(<CvPreview markdown={markdown} />);
  const preview = within(screen.getByRole('region', { name: 'CV page preview' }));
  expect(preview.getByRole('heading', { level: 1 }).textContent).toBe('Alex Mölzer');
  expect(preview.getByText('Engineer').tagName).toBe('STRONG');
  expect(preview.getByText('Berlin').tagName).toBe('EM');
  expect(within(document.querySelector('.cv-preview .cv-paper') as HTMLElement).getAllByRole('listitem')).toHaveLength(2);
  expect(preview.getByRole('cell', { name: 'React' })).toBeTruthy();
  expect(preview.getByRole('link', { name: 'Portfolio' }).getAttribute('href')).toBe('https://example.com');
  expect(preview.getByRole('link', { name: 'alex@example.com' }).getAttribute('href')).toBe('mailto:alex@example.com');
  expect(preview.getAllByRole('link')).toHaveLength(2);
  expect(document.querySelector('img, script, iframe')).toBeNull();
  expect(document.querySelector('.cv-paper br')).toBeTruthy();
  expect(document.querySelector('.cv-print-sheet')?.parentElement).toBe(document.body);
  expect(document.querySelector('.cv-print-sheet .cv-paper')?.innerHTML).toBe(document.querySelector('.cv-preview .cv-paper')?.innerHTML);

  view.rerender(<CvPreview markdown="# Unsaved edit" />);
  expect(document.querySelector('.cv-print-sheet')?.textContent).toBe('Unsaved edit');
  view.unmount();
  expect(document.querySelector('.cv-print-sheet')).toBeNull();
});
