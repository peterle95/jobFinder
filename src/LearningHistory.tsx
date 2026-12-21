import { useEffect, useEffectEvent, useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ruleLabels } from './writingPreferences';
import './LearningHistory.css';

const languages = { english: 'English', german: 'German', both: 'English and German' };
type WritingPreference = { rule: string; language: keyof typeof languages; reviewId: string };
type DocumentReview = {
  id: string; createdAt: string; summary: string; feedback: string[]; suggestions: string[];
  status: string; documentId?: string | null; defects: string[]; learned: string[];
};
type FeedbackHistory = { checkout: string; preferences: WritingPreference[]; reviews: DocumentReview[] };

const reviewTarget = (id: string) => `/settings/review-${id}`;
const pending = 'pending';

function learnedPreference(entry: string, reviewId: string, preferences: WritingPreference[]) {
  // History records the original scope as "omit enclosure (english)", even after edits.
  const [name, scope] = entry.split(/ \((english|german|both)\)$/);
  const rule = name.replaceAll(' ', '_');
  if (!Object.hasOwn(ruleLabels, rule)) return entry;
  const active = preferences.find(item => item.reviewId === reviewId && item.rule === rule);
  const original = scope ? `${ruleLabels[rule]} (${languages[scope as keyof typeof languages]})` : ruleLabels[rule];
  return `${original} — ${active ? `Active: ${languages[active.language]}` : 'No longer active'}`;
}

function ReviewNotes({ title, items }: { title: string; items: string[] }) {
  if (!items.length) return null;
  return <div><h5>{title}</h5><ul>{items.map((item, index) => <li key={index}>{item}</li>)}</ul></div>;
}

function PreferenceRow({ preference, disabled, onSave }: {
  preference: WritingPreference; disabled: boolean; onSave: (newLanguage: string | null) => void;
}) {
  const { rule, language, reviewId } = preference;
  const [scope, setScope] = useState<string>(language);
  const id = useId();
  const label = `${ruleLabels[rule] ?? rule} — ${languages[language]}`;
  return <li className="criterion">
    <strong id={id}>{label}</strong>
    <form className="actions" aria-labelledby={id} onSubmit={event => { event.preventDefault(); onSave(scope); }}>
      <label htmlFor={`scope-${id}`}>Language
        <select id={`scope-${id}`} name="language" aria-label={`Language for ${label}`} value={scope} disabled={disabled}
          onChange={event => setScope(event.target.value)}>
          {Object.entries(languages).map(([value, name]) => <option key={value} value={value}>{name}</option>)}
        </select>
      </label>
      <button type="submit" disabled={disabled || scope === language} aria-label={`Save language for ${label}`}>Save language</button>
      <button type="button" className="danger-button" disabled={disabled} aria-label={`Forget ${label}`} onClick={() => onSave(null)}>Forget</button>
    </form>
    <a href={`#${reviewTarget(reviewId)}`}>View review {reviewId}</a>
  </li>;
}

export default function LearningHistory({ disabled }: { disabled: boolean }) {
  const [history, setHistory] = useState<FeedbackHistory | null>(null);
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [loadError, setLoadError] = useState('');
  const [notice, setNotice] = useState('');
  const refreshVersion = useRef(0);
  const preferencesHeading = useRef<HTMLHeadingElement>(null);
  const rebuilding = history?.reviews.some(review => review.status === pending);

  async function refresh() {
    if (saving) return;
    const version = ++refreshVersion.current;
    try {
      const result = await invoke<FeedbackHistory>('feedback_history');
      if (version !== refreshVersion.current) return;
      setHistory(result);
      setLoadError('');
    } catch (error) {
      if (version === refreshVersion.current) setLoadError(typeof error === 'string' ? error : 'Learning History could not be loaded.');
    }
  }

  const refreshFromEffect = useEffectEvent(() => { void refresh(); });
  useEffect(() => {
    refreshFromEffect();
    window.addEventListener('feedback-changed', refreshFromEffect);
    return () => window.removeEventListener('feedback-changed', refreshFromEffect);
  }, []);

  useEffect(() => {
    if (saving || !rebuilding) return;
    const timer = window.setInterval(refreshFromEffect, 3000);
    return () => window.clearInterval(timer);
  }, [rebuilding, saving]);

  async function save(change: { checkout: string } | (WritingPreference & { newLanguage: string | null })) {
    if (saving || disabled) return;
    ++refreshVersion.current;
    setSaving(true);
    setNotice('');
    try {
      const command = 'checkout' in change ? 'configure_development_harness' : 'update_writing_preference';
      const result = await invoke<FeedbackHistory>(command, change);
      setHistory(result);
      setLoadError('');
      if ('checkout' in change) {
        setDraft(null);
        setNotice(result.checkout ? 'Development Harness enabled.' : 'Development Harness disabled.');
      } else {
        setNotice(change.newLanguage ? 'Writing Preference updated.' : 'Writing Preference forgotten.');
        if (!change.newLanguage) preferencesHeading.current?.focus();
      }
    } catch (error) {
      setNotice(typeof error === 'string' ? error : 'Changes could not be saved. Try again.');
    } finally { setSaving(false); }
  }

  const checkout = draft ?? history?.checkout ?? '';
  const blocked = disabled || saving;
  return <div className="learning-history">
    {loadError && <p role="alert">{loadError}</p>}
    {(history || loadError) && <button type="button" className="quiet-button" disabled={saving} onClick={() => { setNotice(''); void refresh(); }}>Refresh Learning History</button>}
    {!history && !loadError && <p>Loading Learning History…</p>}
    {history && <>
      <form aria-labelledby="harness-title" onSubmit={event => { event.preventDefault(); void save({ checkout: checkout.trim() }); }}>
        <div className="actions"><h3 id="harness-title">Development Harness</h3>
          <span className="status">{history.checkout ? 'On' : 'Off'}</span></div>
        <p className="helper" id="harness-help">Use a trusted, clean jobFinder Git checkout, separate from your read-only Repository. When you apply feedback, OpenCode can change the generator’s source, run tests and rebuild the app automatically. It does not commit or push changes.</p>
        <label htmlFor="harness-checkout">jobFinder checkout path
          <input id="harness-checkout" name="checkout" value={checkout} aria-describedby="harness-help" spellCheck={false}
            autoComplete="off" disabled={blocked} onChange={event => setDraft(event.target.value)} />
        </label>
        {rebuilding && <p className="helper">Wait for the current build to finish before changing the Development Harness.</p>}
        <div className="actions">
          <button type="submit" disabled={blocked || rebuilding || !checkout.trim() || checkout.trim() === history.checkout}>{history.checkout ? 'Update checkout' : 'Enable Development Harness'}</button>
          {history.checkout && <button type="button" disabled={blocked || rebuilding} onClick={() => void save({ checkout: '' })}>Disable Development Harness</button>}
        </div>
      </form>
      <p role="status">{notice}</p>
      <h3 ref={preferencesHeading} tabIndex={-1}>Writing Preferences</h3>
      <p className="helper">These choices apply to future cover letters, even when the Development Harness is off.</p>
      {history.preferences.length ? <ul className="criteria">{history.preferences.map(preference =>
        <PreferenceRow key={`${preference.rule}-${preference.language}-${preference.reviewId}`} preference={preference} disabled={blocked}
          onSave={newLanguage => void save({ ...preference, newLanguage })} />
      )}</ul> : <p>No Writing Preferences saved yet.</p>}
      <h3>Document Reviews</h3>
      {history.reviews.length ? <ol className="criteria">{history.reviews.map(review => <li className="criterion" key={review.id}>
        <h4 id={reviewTarget(review.id)} tabIndex={-1}>Review {review.id}</h4>
        <p className="helper"><time dateTime={review.createdAt}>{new Date(review.createdAt).toLocaleString()}</time>
          {review.documentId && ` · Document ${review.documentId}`}</p>
        <p>{review.summary}</p>
        <ReviewNotes title="Feedback" items={review.feedback} />
        <ReviewNotes title="Writing Preferences learned" items={review.learned.map(entry => learnedPreference(entry, review.id, history.preferences))} />
        <ReviewNotes title="Suggestions" items={review.suggestions} />
        <ReviewNotes title="Generator defects" items={review.defects} />
        <p role="status"><strong>Generator: </strong>{review.status === pending ? 'Testing changes and rebuilding the app…' : review.status}</p>
      </li>)}</ol> : <p>No Document Reviews yet.</p>}
    </>}
  </div>;
}
