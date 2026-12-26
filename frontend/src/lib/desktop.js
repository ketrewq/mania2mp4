import { writable, get } from 'svelte/store';
import { apiUrl } from './config.js';

// null in the browser; { ffmpeg, outputDir, osu } inside the Windows app, where
// osu is null or { folder, skins, currentSkin, maniaSpeed }.
export const desktop = writable(null);

export async function detectDesktop() {
  try {
    const res = await fetch(apiUrl('/v1/info'));
    const info = await res.json();
    if (info?.desktop) desktop.set(info);
  } catch {
    // website: this endpoint doesn't exist
  }
}

export const isDesktop = () => get(desktop) !== null;

// Folder name of an installed beatmap, or null.
export async function installedBeatmap(md5) {
  try {
    const res = await fetch(`/v1/beatmaps/${md5}`);
    return res.ok ? (await res.json()).name : null;
  } catch {
    return null;
  }
}

// Opens the app's file dialog in the Songs folder. Returns a stand-in for a File
// whose content stays with the app, or null when nothing was chosen.
export async function pickBeatmap(md5) {
  const res = await fetch(`/v1/pick-beatmap?md5=${md5 ?? ''}`, { method: 'POST' });
  if (res.status === 204) return null;
  const picked = await res.json();
  if (!res.ok) throw new Error(picked.error);
  return { name: picked.name, size: picked.size, picked: picked.id, wrongFor: picked.matches ? null : md5 };
}

export async function jobAction(renderId, action) {
  await fetch(`/v1/jobs/${renderId}/${action}`, { method: 'POST' }).catch(() => {});
}

// Reports 0..1 until the returned function is called.
export function watchProgress(renderId, onProgress) {
  const timer = setInterval(async () => {
    try {
      const { frame, total } = await (await fetch(`/v1/jobs/${renderId}`)).json();
      if (total > 0) onProgress(frame / total);
    } catch {
      // the next tick tries again
    }
  }, 500);
  return () => clearInterval(timer);
}
