import { afterEach, expect, test, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import CvWorkspace from './CvWorkspace';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.resetAllMocks(); });

test('confirms scoped facts, explicitly resolves conflicts, and accepts a selected-text rewrite without creating a fact', async () => {
  let state = { language: 'en', facts: [] as unknown[], dismissed: [] as string[], revision: 0, review: {
    content: 'Assisted with tests.', reportRunId: '1', periods: [], minimum: null,
    findings: [{ key: 'conflict:location', category: 'conflict', priority: 'required', excerpt: 'Berlin', relatedText: 'Munich', reason: 'Locations disagree', action: 'Confirm current location', target: 'fact' }],
  } as object | null };
  vi.mocked(invoke).mockImplementation(async (_command, args) => {
    const request = (args as { request: Record<string, unknown> }).request;
    if (request.action === 'saveFacts') state = { ...state, facts: request.facts as unknown[], language: String(request.language), revision: state.revision + 1, review: null };
    if (request.action === 'review') state = { ...state, review: { content: request.content, reportRunId: '1', findings: [], periods: [], minimum: null }, revision: state.revision + 1 };
    return { workspace: state, reusable: [], rewrite: request.action === 'rewrite' ? 'Wrote regression tests.' : null };
  });
  const change = vi.fn();
  render(<CvWorkspace evaluationId="7" reportRunId="1" content="Assisted with tests." documentVersion="v1" disabled={false} onBusyChange={() => {}} onRewrite={change} onEdit={() => {}} selection={{ start: 0, end: 20, text: 'Assisted with tests.' }} />);
  await screen.findByText('Locations disagree');
  fireEvent.click(screen.getByRole('button', { name: 'Resolve for this CV' }));
  fireEvent.change(screen.getByLabelText('Confirmed detail'), { target: { value: 'I currently live in Berlin.' } });
  fireEvent.click(screen.getByRole('button', { name: 'Confirm fact for this CV' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('cv_workspace', { request: expect.objectContaining({ action: 'saveFacts', facts: [expect.objectContaining({ statement: 'I currently live in Berlin.', reuse: false, replaces: ['Berlin', 'Munich'] })] }) }));
  await waitFor(() => expect((screen.getByRole('button', { name: 'Suggest rewrite' }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.change(screen.getByLabelText('Rewrite instruction'), { target: { value: 'Make my actual testing contribution specific.' } });
  fireEvent.click(screen.getByRole('button', { name: 'Suggest rewrite' }));
  await screen.findByText('Wrote regression tests.');
  expect(change).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Accept rewrite' }));
  expect(change).toHaveBeenCalledWith({ start: 0, end: 20, text: 'Assisted with tests.' }, 'Wrote regression tests.');
  expect(vi.mocked(invoke).mock.calls.filter(([, args]) => (args as { request: { action: string } }).request.action === 'saveFacts')).toHaveLength(1);
});

test('rechecks edits automatically, preserves findings on failure, and cannot apply a stale rewrite', async () => {
  const workspace = { language: 'en', facts: [], dismissed: [], revision: 1, review: {
    content: 'Assisted with tests.', reportRunId: '1', stale: false,
    findings: [{ key: 'vague:assisted', category: 'vague', priority: 'improvement', excerpt: 'Assisted', relatedText: '', reason: 'Actual contribution needs detail.', action: 'Describe the work.', target: 'edit' }],
  } };
  vi.mocked(invoke).mockImplementation(async (_command, args) => {
    const request = (args as { request: { action: string } }).request;
    if (request.action === 'review') throw new Error('SECRET provider error');
    return { workspace, reusable: [], rewrite: request.action === 'rewrite' ? 'Wrote regression tests.' : null };
  });
  const change = vi.fn();
  const props = { evaluationId: '7', reportRunId: '1', content: 'Assisted with tests.', documentVersion: 'v1', disabled: false, onBusyChange: () => {}, onRewrite: change, onEdit: () => {}, selection: { start: 0, end: 20, text: 'Assisted with tests.' } };
  const view = render(<CvWorkspace {...props} />);
  await screen.findByText('Actual contribution needs detail.');
  fireEvent.click(screen.getByRole('button', { name: 'Suggest rewrite' }));
  await screen.findByText('Wrote regression tests.');
  view.rerender(<CvWorkspace {...props} reportRunId="2" />);
  expect((screen.getByRole('button', { name: 'Accept rewrite' }) as HTMLButtonElement).disabled).toBe(true);
  view.rerender(<CvWorkspace {...props} content="My newer draft" />);
  expect((screen.getByRole('button', { name: 'Accept rewrite' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Reject rewrite' }));
  expect(change).not.toHaveBeenCalled();
  await screen.findByText(/The CV operation could not complete/, {}, { timeout: 3000 });
  expect(invoke).toHaveBeenCalledWith('cv_workspace', { request: expect.objectContaining({ action: 'review', content: 'My newer draft' }) });
  expect(screen.getByText('Actual contribution needs detail.')).toBeTruthy();
  expect(screen.getByText(/Findings need a check/)).toBeTruthy();
  expect(document.body.textContent).not.toContain('SECRET');
});
