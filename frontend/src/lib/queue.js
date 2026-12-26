import { writable, get } from 'svelte/store';
import { renderReplay } from './api.js';
import { RENDER_DEFAULTS } from './config.js';

export const jobs = writable([]);

let seq = 0;
let active = false;

function patch(id, fields) {
  jobs.update((list) => list.map((j) => (j.id === id ? { ...j, ...fields } : j)));
}

export function enqueue(files, name, params = {}) {
  const id = ++seq;
  const job = {
    id,
    name: name || files.osr?.name || `job ${id}`,
    files,
    params: { ...RENDER_DEFAULTS, ...params },
    status: 'queued',
    phase: 'queued',
    progress: 0,
    error: null,
    blobUrl: null,
    filename: `${sanitize(name || 'replay')}.mp4`,
    _xhr: null
  };
  jobs.update((list) => [...list, job]);
  void pump();
  return id;
}

export function remove(id) {
  const job = get(jobs).find((j) => j.id === id);
  if (job?._xhr) job._xhr.abort();
  if (job?.blobUrl) URL.revokeObjectURL(job.blobUrl);
  jobs.update((list) => list.filter((j) => j.id !== id));
  void pump();
}

export function cancel(id) {
  const job = get(jobs).find((j) => j.id === id);
  if (job?._xhr) job._xhr.abort();
  patch(id, { status: 'cancelled', phase: 'cancelled', _xhr: null });
  void pump();
}

export function retry(id) {
  patch(id, { status: 'queued', phase: 'queued', progress: 0, error: null });
  void pump();
}

export function clearFinished() {
  const done = new Set(['done', 'error', 'cancelled']);
  jobs.update((list) => {
    list.forEach((j) => {
      if (done.has(j.status) && j.blobUrl) URL.revokeObjectURL(j.blobUrl);
    });
    return list.filter((j) => !done.has(j.status));
  });
}

function sanitize(s) {
  return (
    String(s)
      .replace(/[^\w.\- ]+/g, '')
      .replace(/\s+/g, '_')
      .slice(0, 80) || 'replay'
  );
}

async function pump() {
  if (active) return;
  const next = get(jobs).find((j) => j.status === 'queued');
  if (!next) return;
  active = true;

  try {
    patch(next.id, { status: 'uploading', phase: 'uploading', progress: 0 });
    const result = await renderReplay(next.files, {
      params: next.params,
      onUpload: (f) => patch(next.id, { progress: f }),
      onPhase: (phase) =>
        patch(next.id, { status: phase, phase, progress: phase === 'rendering' ? null : 0 }),
      onRender: (f) => patch(next.id, { progress: f }),
      onStart: (xhr) => patch(next.id, { _xhr: xhr })
    });
    patch(next.id, {
      status: 'done',
      phase: 'done',
      progress: 1,
      blobUrl: result.blob ? URL.createObjectURL(result.blob) : null,
      size: result.blob?.size ?? result.size,
      path: result.path ?? null,
      renderId: result.renderId ?? null,
      warnings: result.warnings ?? [],
      _xhr: null
    });
  } catch (e) {
    if (e?.name !== 'AbortError') {
      patch(next.id, {
        status: 'error',
        phase: 'error',
        error: e?.message ?? String(e),
        _xhr: null
      });
    }
  } finally {
    active = false;
    void pump();
  }
}
