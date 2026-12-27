import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import App, { type Config } from './App';
import LearningHistory from './LearningHistory';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(), Channel: vi.fn() }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(), emit: vi.fn() }));

const config: Config = {
  repository: 'C:\\sources', careerMaterialPaths: [], workingDirectory: '',
  dbHost: '127.0.0.1', dbPort: 5432, dbName: 'jobfinder', dbUser: 'jobfinder',
};
const review = {
  id: 'r2', documentId: 'd2', createdAt: '2026-12-19T10:00:00Z', summary: 'Revised the closing.',
  feedback: ['Remove the attachment note.'], suggestions: ['Shorten the opening.'],
  defects: ['Wrong verb form.'], learned: ['omit enclosure (english)'], status: 'Unresolved after three attempts.',
};
const preference = { rule: 'omit_enclosure', language: 'english', reviewId: review.id };
const history = { checkout: '', preferences: [preference], reviews: [review] };
const feedback = vi.fn();

Object.assign(HTMLDialogElement.prototype, {
  showModal(this: HTMLDialogElement) { this.open = true; },
  close(this: HTMLDialogElement) { this.open = false; },
});

beforeEach(() => {
  vi.mocked(isTauri).mockReturnValue(true);
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'load_config') return { config };
    if (command === 'run_diagnostics' || command === 'list_remembered_qualifications') return [];
    return feedback(command, args);
  });
  feedback.mockResolvedValue(history);
});
afterEach(() => { cleanup(); vi.useRealTimers(); vi.resetAllMocks(); window.location.hash = ''; });

test('Settings shows the real preference count without requiring Postgres and opens Learning History on demand', async () => {
  window.location.hash = '#/settings';
  vi.mocked(isTauri).mockReturnValue(false);
  const preview = render(<App />);
  fireEvent.click(screen.getByRole('button', { name: /Learning history/ }));
  expect(screen.queryByRole('heading', { name: 'Writing preferences' })).toBeNull();
  expect(feedback).not.toHaveBeenCalled();
  preview.unmount();
  vi.mocked(isTauri).mockReturnValue(true);
  render(<App />);
  const card = await screen.findByRole('button', { name: 'Learning history 1 preference' });
  expect(screen.queryByRole('dialog')).toBeNull();
  fireEvent.click(card);
  await screen.findByText(review.summary);
  expect(invoke).toHaveBeenCalledWith('feedback_history');
  expect(screen.getByRole('dialog', { name: 'Learning history' })).toBeTruthy();
  feedback.mockResolvedValueOnce({ ...history, preferences: [] });
  fireEvent.click(screen.getByRole('button', { name: /Remove Omit the enclosure line/ }));
  await screen.findByText('Writing Preference forgotten.');
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  expect(screen.getByRole('button', { name: 'Learning history 0 preferences' })).toBeTruthy();
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('a saved review link opens Learning History and focuses the review after it loads', async () => {
  window.location.hash = '#/settings/review-r2';
  render(<App />);
  const dialog = await screen.findByRole('dialog', { name: 'Learning history' });
  const target = await within(dialog).findByRole('heading', { name: 'Review r2' });
  expect(document.activeElement).toBe(target);
  fireEvent.click(within(dialog).getByRole('button', { name: 'Close dialog' }));
  expect(window.location.hash).toBe('#/settings');
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('preferences link to their source review and can change scope or be forgotten without deleting the review', async () => {
  const older = { ...review, id: 'r1', createdAt: '2026-12-18T10:00:00Z', summary: 'Earlier letter.', learned: [] };
  feedback.mockResolvedValueOnce({ ...history, reviews: [review, older] });
  render(<LearningHistory disabled={false} />);
  fireEvent.click(await screen.findByText('Omit the enclosure line'));
  fireEvent.click(screen.getByText('Document reviews'));
  fireEvent.click(screen.getByText(review.summary));
  const link = await screen.findByRole('link', { name: 'View review r2' });
  const target = screen.getByRole('heading', { name: 'Review r2' });
  expect(link.getAttribute('href')).toBe(`#${target.id}`);
  expect(target.compareDocumentPosition(screen.getByText(older.summary)) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  const source = within(target.closest('li')!);
  for (const text of [review.summary, ...review.feedback, ...review.suggestions, ...review.defects, review.status]) {
    expect(source.getByText(text, { exact: false })).toBeTruthy();
  }
  expect(source.getByText(/Document d2/)).toBeTruthy();
  const scope = screen.getByRole<HTMLSelectElement>('combobox', { name: /Language for Omit the enclosure line/ });
  expect(scope.value).toBe('english');
  const updated = { ...preference, language: 'both' };
  feedback.mockResolvedValueOnce({ ...history, preferences: [updated] });
  fireEvent.change(scope, { target: { value: updated.language } });
  fireEvent.click(screen.getByRole('button', { name: /Save language for Omit the enclosure line/ }));
  await screen.findByText('Writing Preference updated.');
  expect(invoke).toHaveBeenCalledWith('update_writing_preference', { ...preference, newLanguage: 'both' });
  expect(source.getByText(/Omit the enclosure line \(English\) — Active: English and German/)).toBeTruthy();
  feedback.mockResolvedValueOnce({ ...history, preferences: [] });
  fireEvent.click(screen.getByRole('button', { name: /Remove Omit the enclosure line/ }));
  await screen.findByText('Nothing saved');
  expect(invoke).toHaveBeenCalledWith('update_writing_preference', { ...updated, newLanguage: null });
  expect(source.getByText(/No longer active/)).toBeTruthy();
  expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Writing preferences' }));
});

test('the harness saves a trusted checkout separately, preserves a rejected edit and disables with an empty checkout', async () => {
  const checkout = 'C:\\src\\jobFinder';
  const message = 'Choose a clean checkout.';
  render(<LearningHistory disabled={false} />);
  fireEvent.click(await screen.findByText('Development harness'));
  fireEvent.change(screen.getByLabelText('Harness'), { target: { value: 'On' } });
  const input = await screen.findByRole<HTMLInputElement>('textbox', { name: 'jobFinder checkout path' });
  expect(screen.getByText(/trusted, clean jobFinder Git checkout.*does not commit or push/)).toBeTruthy();
  fireEvent.change(input, { target: { value: checkout } });
  feedback.mockRejectedValueOnce(message);
  const enable = screen.getByRole('button', { name: 'Save changes' });
  fireEvent.click(enable);
  await screen.findByText(message);
  expect(input.value).toBe(checkout);
  feedback.mockResolvedValueOnce({ ...history, checkout });
  fireEvent.click(enable);
  await screen.findByText('Development Harness enabled.');
  expect(invoke).toHaveBeenCalledWith('configure_development_harness', { checkout });
  fireEvent.change(screen.getByLabelText('Harness'), { target: { value: 'Off' } });
  fireEvent.click(enable);
  await screen.findByText('Development Harness disabled.');
  expect(invoke).toHaveBeenCalledWith('configure_development_harness', { checkout: '' });
  expect(screen.queryByRole('textbox')).toBeNull();
});

test('a late history refresh cannot restore a forgotten preference', async () => {
  const message = 'Learning History could not be read.';
  feedback.mockRejectedValueOnce(message);
  render(<LearningHistory disabled={false} />);
  expect((await screen.findByRole('alert')).textContent).toContain(message);
  expect(screen.queryByText('Nothing saved')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Refresh Learning History' }));
  const forget = await screen.findByRole('button', { name: /Remove Omit the enclosure line/ });
  let resolve!: (value: typeof history) => void;
  const stale = new Promise<typeof history>(done => { resolve = done; });
  feedback.mockReturnValueOnce(stale).mockResolvedValueOnce({ ...history, preferences: [] });
  fireEvent(window, new Event('feedback-changed'));
  fireEvent.click(forget);
  await screen.findByText('Writing Preference forgotten.');
  await act(async () => { resolve(history); });
  expect(screen.getByText('Nothing saved')).toBeTruthy();
});

test('feedback changes start polling only for pending rebuilds, preserve drafts and stop at restart instructions or unmount', async () => {
  vi.useFakeTimers();
  const rebuilding = { ...history, reviews: [{ ...review, status: 'pending' }] };
  const status = 'Verified. Restart jobFinder to use the rebuilt generator.';
  const view = await act(async () => render(<LearningHistory disabled={false} />));
  fireEvent.click(screen.getByText('Development harness'));
  fireEvent.change(screen.getByLabelText('Harness'), { target: { value: 'On' } });
  const input = screen.getByRole<HTMLInputElement>('textbox');
  fireEvent.change(input, { target: { value: 'editing' } });
  await act(() => vi.advanceTimersByTimeAsync(10000));
  expect(feedback).toHaveBeenCalledTimes(1);
  feedback.mockResolvedValueOnce(rebuilding).mockResolvedValueOnce(rebuilding).mockResolvedValueOnce({ ...history, reviews: [{ ...review, status }] });
  await act(async () => { window.dispatchEvent(new Event('feedback-changed')); });
  const enable = screen.getByRole<HTMLButtonElement>('button', { name: 'Save changes' });
  expect(enable.disabled).toBe(true);
  await act(() => vi.advanceTimersByTimeAsync(3000));
  expect(screen.getByText(/rebuilding the app/)).toBeTruthy();
  await act(() => vi.advanceTimersByTimeAsync(3000));
  expect(screen.getByText(status, { exact: false })).toBeTruthy();
  expect(enable.disabled).toBe(false);
  expect(input.value).toBe('editing');
  await act(() => vi.advanceTimersByTimeAsync(10000));
  expect(feedback).toHaveBeenCalledTimes(4);
  feedback.mockResolvedValueOnce(rebuilding);
  await act(async () => { window.dispatchEvent(new Event('feedback-changed')); });
  view.unmount();
  await act(() => vi.advanceTimersByTimeAsync(10000));
  expect(feedback).toHaveBeenCalledTimes(5);
});
