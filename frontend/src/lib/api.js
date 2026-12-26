import { apiUrl, RENDER_DEFAULTS } from './config.js';
import { isDesktop, jobAction, watchProgress } from './desktop.js';

export async function healthCheck() {
  try {
    const res = await fetch(apiUrl('/healthz'), { method: 'GET' });
    return res.ok;
  } catch {
    return false;
  }
}

function buildForm({ osr, osz, osk }) {
  const fd = new FormData();
  fd.append('osr', osr, osr.name);
  if (osz && osz.picked === undefined) fd.append('osz', osz, osz.name);
  if (osk) fd.append('osk', osk, osk.name);
  return fd;
}

export function renderReplay(files, opts = {}) {
  const params = { ...RENDER_DEFAULTS, ...(opts.params ?? {}) };
  const qs = new URLSearchParams({
    fps: String(params.fps),
    width: String(params.width),
    height: String(params.height),
    scrollSpeed: String(params.scrollSpeed)
  });
  if (files.osz?.picked !== undefined) qs.set('map', String(files.osz.picked));
  if (params.skin) qs.set('skin', params.skin);

  // The Windows app saves the video itself and answers with its path.
  const renderId = isDesktop() ? crypto.randomUUID() : null;
  let stopWatching = () => {};

  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open('POST', apiUrl(`/v1/${renderId ? `jobs/${renderId}` : 'render'}?${qs.toString()}`));
    xhr.responseType = 'blob';

    xhr.upload.onprogress = (e) => {
      if (e.lengthComputable && opts.onUpload) opts.onUpload(e.loaded / e.total);
    };
    xhr.upload.onload = () => {
      opts.onUpload?.(1);
      opts.onPhase?.('rendering');
      if (renderId) stopWatching = watchProgress(renderId, (f) => opts.onRender?.(f));
    };

    xhr.onload = () => {
      if (xhr.status >= 200 && xhr.status < 300) {
        if (!renderId) resolve({ blob: xhr.response });
        else xhr.response.text().then((t) => resolve({ ...JSON.parse(t), renderId }), reject);
      } else {
        readBlobError(xhr.response).then((msg) =>
          reject(new Error(msg || `render failed (${xhr.status})`))
        );
      }
    };
    xhr.onerror = () =>
      reject(new Error('network error — is the backend running and reachable?'));
    xhr.onabort = () => {
      if (renderId) jobAction(renderId, 'cancel');
      reject(new DOMException('cancelled', 'AbortError'));
    };
    xhr.onloadend = () => stopWatching();

    opts.onPhase?.('uploading');
    opts.onStart?.(xhr);
    xhr.send(buildForm(files));
  });
}

async function readBlobError(blob) {
  try {
    const text = await blob.text();
    const json = JSON.parse(text);
    return json.error ?? text;
  } catch {
    return '';
  }
}

export async function prepareReplay(files) {
  const res = await fetch(apiUrl('/v1/prepare'), { method: 'POST', body: buildForm(files) });
  const json = await res.json().catch(() => ({}));
  if (!res.ok || json.ok === false) {
    throw new Error(json.error ?? `prepare failed (${res.status})`);
  }
  return json;
}
