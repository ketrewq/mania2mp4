<script>
  import { onMount } from 'svelte';
  import { base } from '$app/paths';
  import Dropper from '$lib/components/Dropper.svelte';
  import SkinGallery from '$lib/components/SkinGallery.svelte';
  import SkinSelect from '$lib/components/SkinSelect.svelte';
  import Queue from '$lib/components/Queue.svelte';
  import ProgressBar from '$lib/components/ProgressBar.svelte';
  import { readOsrHeader } from '$lib/osr.js';
  import { lookupByMd5, downloadOsz } from '$lib/mirror.js';
  import { healthCheck } from '$lib/api.js';
  import { enqueue } from '$lib/queue.js';
  import { desktop, installedBeatmap, pickBeatmap } from '$lib/desktop.js';

  const LOGO = `███╗   ███╗ █████╗ ███╗   ██╗██╗ █████╗ ██████╗ ███╗   ███╗██████╗ ██╗  ██╗
████╗ ████║██╔══██╗████╗  ██║██║██╔══██╗╚════██╗████╗ ████║██╔══██╗██║  ██║
██╔████╔██║███████║██╔██╗ ██║██║███████║ █████╔╝██╔████╔██║██████╔╝███████║
██║╚██╔╝██║██╔══██║██║╚██╗██║██║██╔══██║██╔═══╝ ██║╚██╔╝██║██╔═══╝ ╚════██║
██║ ╚═╝ ██║██║  ██║██║ ╚████║██║██║  ██║███████╗██║ ╚═╝ ██║██║          ██║
╚═╝     ╚═╝╚═╝  ╚═╝╚═╝  ╚═══╝╚═╝╚═╝  ╚═╝╚══════╝╚═╝     ╚═╝╚═╝          ╚═╝`;

  let osrFile = $state(null);
  let oszFile = $state(null);
  let oskFile = $state(null);
  let oszAuto = $state(false);
  let installedMap = $state(null); // folder name in osu!'s Songs
  let skinName = $state(''); // skin installed in osu!, '' = built-in theme

  let replayInfo = $state(null);
  let lookup = $state({ state: 'idle', map: null, error: '' });
  let dl = $state({ state: 'idle', progress: 0, error: '' });

  const RESOLUTIONS = [
    { label: '720p', width: 1280, height: 720 },
    { label: '768p', width: 1366, height: 768 },
    { label: '1080p', width: 1920, height: 1080 }
  ];
  const FPS = [30, 60];
  const SPEED = [
    { label: 'slow', value: 18 },
    { label: 'normal', value: 25 },
    { label: 'fast', value: 32 }
  ];
  let resIdx = $state(1);
  let fps = $state(60);
  let speed = $state(25);

  // Start from what osu! itself is set to.
  let osuApplied = false;
  $effect(() => {
    const osu = $desktop?.osu;
    if (!osu || osuApplied) return;
    osuApplied = true;
    skinName = osu.currentSkin ?? '';
    if (osu.maniaSpeed) speed = osu.maniaSpeed;
  });
  let speeds = $derived.by(() => {
    const own = $desktop?.osu?.maniaSpeed;
    if (!own) return SPEED;
    const others = SPEED.filter((s) => s.value !== own);
    return [...others, { label: `osu! (${own})`, value: own }].sort((a, b) => a.value - b.value);
  });
  let showOptions = $state(false);

  let backend = $state('checking');
  let justQueued = $state('');

  onMount(async () => {
    backend = (await healthCheck()) ? 'online' : 'offline';
  });

  let canRender = $derived(!!osrFile && (!!oszFile || !!installedMap));

  async function onReplay(file) {
    replayInfo = null;
    installedMap = null;
    lookup = { state: 'idle', map: null, error: '' };
    dl = { state: 'idle', progress: 0, error: '' };
    if (!file) return;
    try {
      replayInfo = await readOsrHeader(file);
    } catch (e) {
      replayInfo = { error: e?.message ?? 'could not read replay' };
      return;
    }
    if ($desktop?.osu) {
      const name = await installedBeatmap(replayInfo.beatmapMd5);
      if (osrFile !== file) return;
      installedMap = name;
    }
    if (!oszFile && !installedMap) autoLookup();
  }

  async function autoLookup() {
    if (!replayInfo?.beatmapMd5) return;
    lookup = { state: 'searching', map: null, error: '' };
    try {
      const map = await lookupByMd5(replayInfo.beatmapMd5);
      lookup = map ? { state: 'found', map, error: '' } : { state: 'notfound', map: null, error: '' };
    } catch (e) {
      lookup = { state: 'error', map: null, error: e?.message ?? 'lookup failed' };
    }
  }

  async function autoDownload() {
    const map = lookup.map;
    if (!map) return;
    dl = { state: 'downloading', progress: 0, error: '' };
    try {
      const label = [map.artist, map.title].filter(Boolean).join(' - ') || `set-${map.setId}`;
      const file = await downloadOsz(map.setId, (f) => (dl = { ...dl, progress: f }), `${label}.osz`);
      oszFile = file;
      oszAuto = true;
      dl = { state: 'done', progress: 1, error: '' };
    } catch (e) {
      dl = { state: 'error', progress: 0, error: e?.message ?? 'download failed' };
    }
  }

  function onBeatmap(file) {
    if (file) oszAuto = false;
    else dl = { state: 'idle', progress: 0, error: '' };
  }

  function onSkinFromGallery(file) {
    oskFile = file;
  }

  function jobName() {
    const player = replayInfo?.player?.trim();
    const song = lookup.map ? [lookup.map.artist, lookup.map.title].filter(Boolean).join(' - ') : '';
    const folder = oszFile ? oszFile.picked !== undefined && oszFile.name : installedMap;
    if (player && folder) {
      return `${player} — ${folder.replace(/^\d+ /, '').replace(/\.osz$/i, '')}`;
    }
    if (player && song) return `${player} — ${song}`;
    if (player) return `${player} — ${osrFile?.name ?? 'replay'}`;
    return oszFile?.name?.replace(/\.osz$/i, '') || osrFile?.name || 'replay';
  }

  function render() {
    if (!canRender) return;
    const name = jobName();
    enqueue({ osr: osrFile, osz: oszFile, osk: oskFile }, name, {
      fps,
      width: RESOLUTIONS[resIdx].width,
      height: RESOLUTIONS[resIdx].height,
      scrollSpeed: speed,
      skin: oskFile ? '' : skinName
    });
    justQueued = name;
    osrFile = null;
    oszFile = null;
    oskFile = null;
    oszAuto = false;
    installedMap = null;
    replayInfo = null;
    lookup = { state: 'idle', map: null, error: '' };
    dl = { state: 'idle', progress: 0, error: '' };
    setTimeout(() => (justQueued = ''), 4000);
  }

  let copied = $state(false);
  async function copyPath() {
    try {
      await navigator.clipboard.writeText('%LOCALAPPDATA%\\osu!\\Data\\r');
      copied = true;
      setTimeout(() => (copied = false), 1500);
    } catch {
      copied = false;
    }
  }
</script>

<div class="stage" class:fit={$desktop}>
  <div class="left">
    <div class="logoband">
      <pre class="logo" role="img" aria-label="mania2mp4">{LOGO}</pre>
      <div class="subline">
        <span class="status" data-b={backend}><span class="dot" aria-hidden="true">●</span>{backend}</span>
      </div>
    </div>

    <div class="droppers">
      <Dropper kind="osr" title="replay" bind:file={osrFile} onfile={onReplay}>
        {#if replayInfo && !replayInfo.error}
          <div class="sub">{replayInfo.player || 'unknown'} · {replayInfo.modeName}</div>
        {:else if replayInfo?.error}
          <div class="sub danger">! {replayInfo.error}</div>
        {:else}
          <div class="sub muted">
            usually in <code>%LOCALAPPDATA%\osu!\Data\r</code> or your osu! folder’s <code>\Replays</code>
            <button class="mini" onclick={copyPath}>{copied ? 'copied' : 'copy'}</button>
          </div>
        {/if}
      </Dropper>

      <Dropper
        kind="osz"
        title="beatmap"
        bind:file={oszFile}
        onfile={onBeatmap}
        onbrowse={$desktop ? () => pickBeatmap(replayInfo?.beatmapMd5) : undefined}
        badge={oszAuto ? 'auto-found' : ''}
      >
        {#if !replayInfo}
          <span></span>
        {:else if oszFile?.wrongFor && oszFile.wrongFor === replayInfo.beatmapMd5}
          <div class="sub danger">! this isn’t the map the replay was played on</div>
        {:else if installedMap}
          <div class="sub ok">
            {oszFile ? 'using the file above' : `✓ found in your osu! folder: ${installedMap}`}
          </div>
        {:else if lookup.state === 'searching'}
          <div class="sub">searching mirrors…</div>
        {:else if lookup.state === 'found'}
          <div class="found">
            <div class="mapline" title={`${lookup.map.artist} - ${lookup.map.title}`}>
              {[lookup.map.artist, lookup.map.title].filter(Boolean).join(' - ') || `set ${lookup.map.setId}`}
              <span class="muted">· {lookup.map.mirror}</span>
            </div>
            {#if dl.state === 'downloading'}
              <ProgressBar value={dl.progress} label="downloading" />
            {:else if dl.state === 'error'}
              <div class="sub danger">! {dl.error} <button class="mini" onclick={autoDownload}>retry</button></div>
            {:else if dl.state === 'done'}
              <div class="sub ok">✓ loaded</div>
            {:else}
              <button class="mini solid" onclick={autoDownload}>download &amp; use</button>
            {/if}
          </div>
        {:else if lookup.state === 'notfound' || lookup.state === 'error'}
          <div class="sub muted">couldn’t auto-find — drop the <code>.osz</code>.</div>
        {/if}
      </Dropper>

      <Dropper kind="osk" title="skin" bind:file={oskFile}>
        {#if $desktop}
          <SkinSelect bind:value={skinName} skins={$desktop.osu?.skins ?? []} disabled={!!oskFile} />
        {:else}
          {#if !oskFile}<div class="sub muted">optional — without one, the built-in theme is used.</div>{/if}
          <SkinGallery onselect={onSkinFromGallery} />
        {/if}
      </Dropper>
    </div>

    <div class="controls">
      <button class="primary render" disabled={!canRender} onclick={render}>render mp4</button>
      <button class="opts" onclick={() => (showOptions = !showOptions)} aria-expanded={showOptions}>
        options {showOptions ? '▴' : '▾'}
      </button>
      {#if $desktop && !$desktop.ffmpeg}
        <span class="danger">! ffmpeg.exe is missing — put it next to mania2mp4.exe</span>
      {/if}
      {#if justQueued}<span class="queued ok">→ {justQueued}</span>{/if}
    </div>

    {#if showOptions}
      <div class="options">
        <div class="opt">
          <span class="lbl">resolution</span>
          <div class="seg">
            {#each RESOLUTIONS as r, i}
              <button class:on={resIdx === i} onclick={() => (resIdx = i)}>{r.label}</button>
            {/each}
          </div>
        </div>
        <div class="opt">
          <span class="lbl">fps</span>
          <div class="seg">
            {#each FPS as f}
              <button class:on={fps === f} onclick={() => (fps = f)}>{f}</button>
            {/each}
          </div>
        </div>
        <div class="opt">
          <span class="lbl">scroll</span>
          <div class="seg">
            {#each speeds as s}
              <button class:on={speed === s.value} onclick={() => (speed = s.value)}>{s.label}</button>
            {/each}
          </div>
        </div>
      </div>
    {/if}

    <Queue />
  </div>

  <aside class="right" aria-hidden="true">
    <img class="maria" src="{base}/maria.png" alt="" />
  </aside>
</div>

<style>
  .stage {
    display: flex;
    align-items: stretch;
    /*gap: 16px;*/
  }
  .left {
    flex: 0 0 640px;
    max-width: 640px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 22px;
  }
  .right {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    align-items: flex-start;
    justify-content: center;
  }
  .maria {
    height: 100%;
    width: auto;
    max-width: 100%;
    display: block;
    object-fit: contain;
    object-position: center top;
  }

  .logoband {
    container-type: inline-size;
  }
  .logo {
    margin: 0;
    font-family: var(--mono);
    font-weight: 400;
    color: var(--accent);
    white-space: pre;
    overflow: hidden;
    letter-spacing: 0;
    line-height: 1;
    font-size: clamp(4px, 2cqw, 22px);
  }
  .subline {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    margin-top: 8px;
    font-size: 12px;
    color: var(--fg3);
  }
  .status {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .status .dot {
    font-size: 8px;
    color: var(--fg4);
  }
  .status[data-b='online'] .dot {
    color: var(--ok-bright);
  }
  .status[data-b='offline'] .dot {
    color: var(--danger-bright);
  }

  .droppers {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .sub {
    font-size: 12px;
    line-height: 1.5;
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  code {
    background: var(--inset);
    padding: 0 4px;
    color: var(--fg2);
    font-family: var(--mono);
    font-size: 11px;
  }
  .danger {
    color: var(--danger-bright);
  }
  .ok {
    color: var(--ok-bright);
  }
  .found {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .mapline {
    font-size: 12px;
    color: var(--fg1);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mini {
    padding: 3px 9px;
    font-size: 12px;
    font-weight: 400;
  }
  .mini.solid {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: var(--accent);
    font-weight: 700;
    align-self: flex-start;
  }
  .mini.solid:hover {
    background: var(--accent-bright);
    border-color: var(--accent-bright);
  }

  .controls {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .render {
    font-size: 14px;
  }
  .queued {
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 100%;
  }
  .options {
    display: flex;
    flex-wrap: wrap;
    gap: 20px;
    margin-top: -8px;
  }
  .opt {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .lbl {
    font-size: 11px;
    color: var(--fg3);
  }
  .seg {
    display: flex;
  }
  .seg button {
    border-right-width: 0;
    padding: 5px 12px;
    font-size: 12px;
    font-weight: 400;
  }
  .seg button:last-child {
    border-right-width: 1px;
  }
  .seg button.on {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: var(--accent);
    font-weight: 700;
  }

  @media (max-width: 1180px) {
    .stage {
      flex-direction: column;
    }
    .right {
      display: none;
    }
  }

  /* In the app window a long queue scrolls by itself. */
  .fit {
    flex-direction: row;
    height: 100%;
  }
  .fit .left {
    flex: 0 1 640px;
    overflow-y: auto;
  }
  .fit .left > :global(*) {
    flex-shrink: 0;
  }
  .fit .left > :global(.queue) {
    flex: 1 0 130px;
    height: 0;
    overflow-y: auto;
  }
</style>
