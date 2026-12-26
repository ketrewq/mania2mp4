import { base } from '$app/paths';

function skinUrl(path) {
  const enc = String(path)
    .split('/')
    .map(encodeURIComponent)
    .join('/');
  return `${base}/skins/${enc}`;
}

export async function loadManifest() {
  try {
    const res = await fetch(`${base}/skins/manifest.json`, { headers: { accept: 'application/json' } });
    if (!res.ok) return [];
    const data = await res.json();
    return Array.isArray(data?.skins) ? data.skins : [];
  } catch {
    return [];
  }
}

export function skinPreviewUrl(entry) {
  return entry.preview ? skinUrl(entry.preview) : null;
}

export async function loadSkinFile(entry) {
  const res = await fetch(skinUrl(entry.file));
  if (!res.ok) throw new Error(`could not load skin "${entry.name}" (${res.status})`);
  const blob = await res.blob();
  const head = new Uint8Array(await blob.slice(0, 4).arrayBuffer());
  if (!(head[0] === 0x50 && head[1] === 0x4b)) {
    throw new Error(`bundled skin "${entry.file}" is not a valid .osk archive`);
  }
  const basename = entry.file.split('/').pop() || 'skin.osk';
  return new File([blob], basename, { type: 'application/octet-stream' });
}
