import { mockIPC } from '@tauri-apps/api/mocks';
import type { Config } from './App';

// Browser-only, in-memory data for /?preview=settings#/settings.
let config: Config = {
  repository: 'C:\\Career', englishPrimaryCvPath: 'C:\\Career\\CV.md', germanPrimaryCvPath: 'C:\\Career\\Lebenslauf.md',
  careerMaterialPaths: ['C:\\Career\\Portfolio.pdf'], decisionProvider: 'gemini', decisionEndpoint: '',
  dbHost: '127.0.0.1', dbPort: 5432, dbUser: 'jobfinder', dbName: 'jobfinder', workingDirectory: '',
};
let answers = ['German · C1', 'Work authorization · EU', 'Notice period · 4 weeks'];
const history = {
  checkout: '',
  preferences: ['Use active voice', 'Keep cover letters under 300 words'].map(rule => ({ rule, language: 'english', reviewId: '2' })),
  reviews: [
    { id: '2', title: 'English CV', createdAt: '2026-12-18T12:00:00', summary: 'Shortened the profile and highlighted project outcomes.' },
    { id: '1', title: 'Cover letter', createdAt: '2026-12-12T12:00:00', summary: 'Removed the generic opening paragraph.' },
  ].map(review => ({ ...review, feedback: [], suggestions: [], defects: [], learned: [], status: 'Complete' })),
};
mockIPC((command, payload) => {
  const args = payload as Record<string, unknown>;
  switch (command) {
    case 'load_config': return { config };
    case 'save_config':
      config = args.config as Config;
      return { status: 'ready', message: 'Saved in preview' };
    case 'run_diagnostics':
      return ['configuration', 'decision-engine', 'opencode', 'postgres', 'migrations'].map(id => ({ id, status: 'ready' }));
    case 'list_remembered_qualifications':
      return answers.map(normalizedStatement => ({ normalizedStatement, verdict: 'have', updatedAt: '2026-12-18' }));
    case 'delete_remembered_qualification':
      answers = answers.filter(answer => answer !== args.statement);
      return;
    case 'feedback_history': return { ...history };
    case 'configure_development_harness':
      history.checkout = String(args.checkout);
      return { ...history };
    case 'update_writing_preference':
      history.preferences = history.preferences.flatMap(item => item.rule !== args.rule ? [item]
        : args.newLanguage ? [{ ...item, language: String(args.newLanguage) }] : []);
      return { ...history };
    default: throw new Error('Unavailable in preview');
  }
}, { shouldMockEvents: true });
