import { useEffect, useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import './OpenCodeModels.css';

type Model = { id: string; name: string; efforts: string[] };
type Catalog = { models: Model[]; current: string | null };

function describe(models: Model[], reference?: string | null) {
  const [id, effort] = reference?.split('#') ?? [];
  const model = models.find(item => item.id === id);
  return {
    model, effort,
    available: !!model && (!effort || model.efforts.includes(effort)),
    label: `${model ? `${model.name} · ${model.id.split('/')[0]}` : id || 'OpenCode default'} · Effort: ${effort || 'default'}`,
  };
}

// Shared across the generation controls and the review sidebar for this app session.
export function useOpenCodeModels(enabled: boolean, busy: boolean) {
  const dialog = useRef<HTMLDialogElement>(null);
  const title = useId();
  const [catalog, setCatalog] = useState<Catalog>();
  const [loading, setLoading] = useState(false);
  const [failed, setFailed] = useState(false);
  const [selection, select] = useState<string>();
  const [candidate, setCandidate] = useState<string>();
  const [query, setQuery] = useState('');
  const pending = useRef(false);
  const models = catalog?.models ?? [];
  const current = selection ?? catalog?.current;
  const active = describe(models, current);
  const next = describe(models, candidate ?? current);
  const matches = models.filter(item => `${item.name} ${item.id}`.toLowerCase().includes(query.trim().toLowerCase()));

  async function refresh() {
    if (pending.current) return;
    pending.current = true;
    setLoading(true);
    try {
      const result = await invoke<Catalog>('opencode_models');
      if (!Array.isArray(result?.models)) throw new Error();
      setCatalog(result);
      setFailed(false);
    } catch { setFailed(true); }
    finally { pending.current = false; setLoading(false); }
  }

  function open() {
    setCandidate(undefined);
    setQuery('');
    dialog.current?.showModal();
    void refresh();
  }

  useEffect(() => {
    if (!enabled || busy) return;
    void refresh();
    function onFocus() {
      if (dialog.current && !dialog.current.open) void refresh();
    }
    window.addEventListener('focus', onFocus);
    return () => window.removeEventListener('focus', onFocus);
  }, [enabled, busy]);

  useEffect(() => {
    if (!enabled || busy) return;
    let prefix = -Infinity;
    function shortcut(event: KeyboardEvent) {
      if (event.defaultPrevented || event.isComposing || event.repeat || !dialog.current || dialog.current.open) return;
      if (event.target instanceof HTMLElement && (event.target.isContentEditable || event.target.matches('input,textarea,select'))) return;
      const key = event.key.toLowerCase();
      if (key === 'm' && event.timeStamp - prefix < 1500) {
        event.preventDefault();
        open();
      }
      prefix = key === 'x' && event.ctrlKey && !event.altKey && !event.metaKey ? event.timeStamp : -Infinity;
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, [enabled, busy]);

  const gate = (current || (catalog && !catalog.models.length)) && !active.available
    ? 'The selected OpenCode model or effort is unavailable. Choose another or refresh models.' : '';
  const trigger = (label: string) => enabled && <button className="model-trigger" type="button" disabled={busy} onClick={open} aria-haspopup="dialog"
    title="Choose model and effort (Ctrl+X then M)">
    <span>{label} · {selection ? 'Selected' : 'Automatic'} · Change</span>
    <strong>{!catalog ? loading ? 'Loading models…' : 'Models unavailable · Retry' : active.label}</strong>
  </button>;
  const picker = enabled && <dialog ref={dialog} className="model-picker" aria-labelledby={title}>
    <h1 id={title}>OpenCode model</h1>
    <p className="helper">For documents, feedback and generator fixes in this session.</p>
    <label>Find a model<input type="search" autoFocus value={query} placeholder="Search by model or provider"
      onChange={event => setQuery(event.target.value)} /></label>
    <div className="model-toolbar">
      <span role="status">{loading ? 'Loading models…' : `${matches.length} models`}</span>
      <button type="button" disabled={loading} onClick={() => void refresh()}>Refresh models</button>
    </div>
    {failed && <p className="field-error" role="alert">Could not refresh OpenCode models. {catalog ? 'Showing the last list.' : 'Check OpenCode and retry.'}</p>}
    {!loading && !failed && !matches.length && <p>{models.length ? 'No matching models.' : 'No chat models available. Connect a provider in OpenCode.'}</p>}
    <div className="model-list" role="radiogroup" aria-label="Available models">
      {matches.map(item => <label key={item.id}>
        <input type="radio" name="opencode-model" value={item.id} checked={item.id === next.model?.id}
          onChange={() => setCandidate(item.id)} />
        <span>{item.name}<small>{item.id}</small></span>
      </label>)}
    </div>
    {next.model && <label>Effort for {next.model.name}
      <select value={next.effort ?? ''} disabled={!next.model.efforts.length && !next.effort}
        onChange={event => setCandidate(`${next.model?.id}${event.target.value ? `#${event.target.value}` : ''}`)}>
        <option value="">Default</option>
        {next.effort && !next.available && <option disabled value={next.effort}>{next.effort} (unavailable)</option>}
        {next.model.efforts.map(effort => <option key={effort} value={effort}>{effort}</option>)}
      </select>
    </label>}
    <p className="helper">Automatic: {describe(models, catalog?.current).label}</p>
    <div className="actions">
      <button type="button" onClick={() => { select(undefined); dialog.current?.close(); }}>Follow OpenCode</button>
      <button type="button" onClick={() => dialog.current?.close()}>Cancel</button>
      <button type="button" className="primary" disabled={loading || !next.available || !next.model || !matches.includes(next.model)}
        onClick={() => { select(candidate ?? current ?? undefined); dialog.current?.close(); }}>Use model</button>
    </div>
  </dialog>;
  return { trigger: trigger('OpenCode'), feedbackTrigger: trigger('OpenCode for feedback'), picker, gate,
    model: active.available ? current ?? undefined : undefined };
}
