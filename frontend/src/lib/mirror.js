const MIRRORS = [
  {
    name: 'osu.direct',
    md5: (h) => `https://osu.direct/api/v2/md5/${h}`,
    set: (id) => `https://osu.direct/api/v2/s/${id}`,
    download: (id) => `https://osu.direct/api/d/${id}?noVideo=1`
  },
  {
    name: 'catboy.best',
    md5: (h) => `https://catboy.best/api/v2/md5/${h}`,
    download: (id) => `https://catboy.best/d/${id}n`
  }
];

async function enrich(mirror, meta) {
  if ((meta.title && meta.artist) || !mirror.set || !meta.setId) return meta;
  try {
    const res = await fetch(mirror.set(meta.setId), { headers: { accept: 'application/json' } });
    if (!res.ok) return meta;
    const s = await res.json();
    return {
      ...meta,
      title: meta.title ?? s.title ?? null,
      artist: meta.artist ?? s.artist ?? null,
      creator: meta.creator ?? s.creator ?? null
    };
  } catch {
    return meta;
  }
}

function normalize(json) {
  if (!json || typeof json !== 'object') return null;
  const setId =
    json.beatmapset_id ?? json.beatmapsetID ?? json.set_id ?? json.beatmapset?.id ?? null;
  if (!setId) return null;
  const set = json.beatmapset ?? json;
  return {
    setId,
    title: set.title ?? json.title ?? null,
    artist: set.artist ?? json.artist ?? null,
    creator: set.creator ?? json.creator ?? null,
    version: json.version ?? json.difficulty ?? null
  };
}

export async function lookupByMd5(md5) {
  for (const m of MIRRORS) {
    try {
      const res = await fetch(m.md5(md5), { headers: { accept: 'application/json' } });
      if (!res.ok) continue;
      const meta = normalize(await res.json());
      if (meta) return { mirror: m.name, ...(await enrich(m, meta)) };
    } catch {
      continue;
    }
  }
  return null;
}

export async function downloadOsz(setId, onProgress, filename = `${setId}.osz`) {
  let lastErr;
  for (const m of MIRRORS) {
    try {
      const res = await fetch(m.download(setId));
      if (!res.ok || !res.body) {
        lastErr = new Error(`${m.name} returned ${res.status}`);
        continue;
      }
      const total = Number(res.headers.get('content-length')) || 0;
      const reader = res.body.getReader();
      const chunks = [];
      let received = 0;
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        chunks.push(value);
        received += value.length;
        if (onProgress && total) onProgress(Math.min(1, received / total));
      }
      const blob = new Blob(chunks, { type: 'application/octet-stream' });
      const head = new Uint8Array(await blob.slice(0, 4).arrayBuffer());
      if (!(head[0] === 0x50 && head[1] === 0x4b)) {
        lastErr = new Error(`${m.name} did not return a valid archive`);
        continue;
      }
      if (onProgress) onProgress(1);
      return new File([blob], filename, { type: 'application/octet-stream' });
    } catch (e) {
      lastErr = e;
    }
  }
  throw lastErr ?? new Error('all mirrors failed');
}
