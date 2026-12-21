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

test('Learning History is desktop only and loads when expanded without requiring Postgres', async () => {
  window.location.hash = '#/settings';
  vi.mocked(isTauri).mockReturnValue(false);
  const preview = render(<App />);
  expect(screen.queryByRole('region', { name: 'Learning History' })).toBeNull();
  preview.unmount();
  vi.mocked(isTauri).mockReturnValue(true);
  render(<App />);
  await screen.findByText(/Saved settings loaded/);
  const toggle = screen.getByRole('button', { name: /Learning History/ });
  expect(toggle.getAttribute('aria-expanded')).toBe('false');
  fireEvent(window, new Event('feedback-changed'));
  expect(feedback).not.toHaveBeenCalled();
  fireEvent.click(toggle);
  await screen.findByText(review.summary);
  expect(invoke).toHaveBeenCalledWith('feedback_history');
  expect(toggle.getAttribute('aria-expanded')).toBe('true');
  fireEvent.click(toggle);
  fireEvent(window, new Event('feedback-changed'));
  expect(feedback).toHaveBeenCalledTimes(1);
});

test('preferences link to their source review and can change scope or be forgotten without deleting the review', async () => {
  const older = { ...review, id: 'r1', createdAt: '2026-12-18T10:00:00Z', summary: 'Earlier letter.', learned: [] };
  feedback.mockResolvedValueOnce({ ...history, reviews: [review, older] });
  render(<LearningHistory disabled={false} />);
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
  fireEvent.click(screen.getByRole('button', { name: /Forget Omit the enclosure line/ }));
  await screen.findByText(/No Writing Preferences/);
  expect(invoke).toHaveBeenCalledWith('update_writing_preference', { ...updated, newLanguage: null });
  expect(source.getByText(/No longer active/)).toBeTruthy();
  expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Writing Preferences' }));
});

test('the harness saves a trusted checkout separately, preserves a rejected edit and disables with an empty checkout', async () => {
  const checkout = 'C:\\src\\jobFinder';
  const message = 'Choose a clean checkout.';
  render(<LearningHistory disabled={false} />);
  const input = await screen.findByRole<HTMLInputElement>('textbox', { name: 'jobFinder checkout path' });
  expect(screen.getByText(/trusted, clean jobFinder Git checkout.*does not commit or push/)).toBeTruthy();
  fireEvent.change(input, { target: { value: checkout } });
  feedback.mockRejectedValueOnce(message);
  const enable = screen.getByRole('button', { name: 'Enable Development Harness' });
  fireEvent.click(enable);
  await screen.findByText(message);
  expect(input.value).toBe(checkout);
  feedback.mockResolvedValueOnce({ ...history, checkout });
  fireEvent.click(enable);
  const disable = await screen.findByRole('button', { name: 'Disable Development Harness' });
  expect(invoke).toHaveBeenCalledWith('configure_development_harness', { checkout });
  fireEvent.click(disable);
  await screen.findByText('Development Harness disabled.');
  expect(invoke).toHaveBeenCalledWith('configure_development_harness', { checkout: '' });
  expect(input.value).toBe('');
});

test('a late history refresh cannot restore a forgotten preference', async () => {
  const message = 'Learning History could not be read.';
  feedback.mockRejectedValueOnce(message);
  render(<LearningHistory disabled={false} />);
  expect((await screen.findByRole('alert')).textContent).toContain(message);
  expect(screen.queryByText(/No Writing Preferences/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Refresh Learning History' }));
  const forget = await screen.findByRole('button', { name: /Forget Omit the enclosure line/ });
  let resolve!: (value: typeof history) => void;
  const stale = new Promise<typeof history>(done => { resolve = done; });
  feedback.mockReturnValueOnce(stale).mockResolvedValueOnce({ ...history, preferences: [] });
  fireEvent(window, new Event('feedback-changed'));
  fireEvent.click(forget);
  await screen.findByText('Writing Preference forgotten.');
  await act(async () => { resolve(history); });
  expect(screen.getByText(/No Writing Preferences/)).toBeTruthy();
});

test('feedback changes start polling only for pending rebuilds, preserve drafts and stop at restart instructions or unmount', async () => {
  vi.useFakeTimers();
  const rebuilding = { ...history, reviews: [{ ...review, status: 'pending' }] };
  const status = 'Verified. Restart jobFinder to use the rebuilt generator.';
  const view = await act(async () => render(<LearningHistory disabled={false} />));
  const input = screen.getByRole<HTMLInputElement>('textbox');
  fireEvent.change(input, { target: { value: 'editing' } });
  await act(() => vi.advanceTimersByTimeAsync(10000));
  expect(feedback).toHaveBeenCalledTimes(1);
  feedback.mockResolvedValueOnce(rebuilding).mockResolvedValueOnce(rebuilding).mockResolvedValueOnce({ ...history, reviews: [{ ...review, status }] });
  await act(async () => { window.dispatchEvent(new Event('feedback-changed')); });
  const enable = screen.getByRole<HTMLButtonElement>('button', { name: 'Enable Development Harness' });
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
