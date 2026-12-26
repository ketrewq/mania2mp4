const MODES = ['osu!', 'taiko', 'catch', 'mania'];

class Reader {
  constructor(bytes) {
    this.b = bytes;
    this.i = 0;
  }
  u8() {
    return this.b[this.i++];
  }
  i32() {
    const v =
      this.b[this.i] |
      (this.b[this.i + 1] << 8) |
      (this.b[this.i + 2] << 16) |
      (this.b[this.i + 3] << 24);
    this.i += 4;
    return v;
  }
  uleb() {
    let result = 0;
    let shift = 0;
    for (;;) {
      const byte = this.b[this.i++];
      result |= (byte & 0x7f) << shift;
      if ((byte & 0x80) === 0) break;
      shift += 7;
      if (shift > 35) throw new Error('uleb128 too long');
    }
    return result >>> 0;
  }
  str() {
    const marker = this.u8();
    if (marker === 0x00) return '';
    if (marker !== 0x0b) throw new Error('bad string marker');
    const len = this.uleb();
    const slice = this.b.subarray(this.i, this.i + len);
    this.i += len;
    return new TextDecoder('utf-8').decode(slice);
  }
}

export async function readOsrHeader(file) {
  const bytes = new Uint8Array(await file.slice(0, 4096).arrayBuffer());
  const r = new Reader(bytes);
  const mode = r.u8();
  const version = r.i32();
  const beatmapMd5 = r.str();
  const player = r.str();

  if (!/^[a-f0-9]{32}$/i.test(beatmapMd5)) {
    throw new Error('could not read beatmap hash from replay');
  }
  return {
    mode,
    modeName: MODES[mode] ?? `mode ${mode}`,
    version,
    beatmapMd5: beatmapMd5.toLowerCase(),
    player
  };
}
