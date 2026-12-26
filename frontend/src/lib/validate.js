const EXT = {
  osr: '.osr',
  osz: '.osz',
  osk: '.osk'
};

const LABEL = {
  osr: 'replay',
  osz: 'beatmap',
  osk: 'skin'
};

export function slotLabel(slot) {
  return LABEL[slot] ?? slot;
}

export function slotExt(slot) {
  return EXT[slot] ?? '';
}

function isZip(bytes) {
  if (bytes.length < 4) return false;
  return (
    bytes[0] === 0x50 &&
    bytes[1] === 0x4b &&
    (bytes[2] === 0x03 || bytes[2] === 0x05 || bytes[2] === 0x07) &&
    (bytes[3] === 0x04 || bytes[3] === 0x06 || bytes[3] === 0x08)
  );
}

function looksLikeOsr(bytes) {
  if (bytes.length < 7) return false;
  const mode = bytes[0];
  if (mode > 3) return false;
  const marker = bytes[5];
  return marker === 0x00 || marker === 0x0b;
}

export async function validateFile(slot, file) {
  const ext = EXT[slot];
  const name = (file.name || '').toLowerCase();

  if (!name.endsWith(ext)) {
    return { ok: false, error: `expected a ${ext} file, got "${file.name}"` };
  }
  if (file.size === 0) {
    return { ok: false, error: 'file is empty' };
  }
  if (file.size > 256 * 1024 * 1024) {
    return { ok: false, error: 'file exceeds the 256 MB limit' };
  }

  const head = new Uint8Array(await file.slice(0, 16).arrayBuffer());

  if (slot === 'osz' || slot === 'osk') {
    if (!isZip(head)) {
      return { ok: false, error: `${ext} is not a valid archive (bad header)` };
    }
  } else if (slot === 'osr') {
    if (!looksLikeOsr(head)) {
      return { ok: false, error: 'this does not look like a valid .osr replay' };
    }
  }

  return { ok: true };
}
