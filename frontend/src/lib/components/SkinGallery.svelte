<script>
  import { loadManifest, loadSkinFile, skinPreviewUrl } from '$lib/skins.js';

  let { onselect } = $props();

  let open = $state(false);
  let loading = $state(false);
  let error = $state('');
  let skins = $state([]);
  let loaded = $state(false);
  let activeId = $state(null);

  async function toggle() {
    open = !open;
    if (open && !loaded) {
      skins = await loadManifest();
      loaded = true;
    }
  }

  async function pick(entry) {
    error = '';
    loading = true;
    activeId = entry.id;
    try {
      const file = await loadSkinFile(entry);
      onselect(file, entry);
      open = false;
    } catch (e) {
      error = e?.message ?? String(e);
    } finally {
      loading = false;
    }
  }
</script>

<div class="gallery">
  <button class="toggle" onclick={toggle} aria-expanded={open}>
    <span>example skins</span>
    <span class="chev">{open ? '▴' : '▾'}</span>
  </button>

  {#if open}
    {#if !loaded}
      <div class="note muted">loading…</div>
    {:else if skins.length === 0}
      <div class="note muted">
        no default skins bundled yet — add them under <span class="mono">static/skins/</span>
        (see README).
      </div>
    {:else}
      <div class="grid">
        {#each skins as s (s.id)}
          {@const preview = skinPreviewUrl(s)}
          <button
            class="card"
            class:active={activeId === s.id}
            disabled={loading}
            onclick={() => pick(s)}
            title={s.note ?? s.name}
          >
            <div class="thumb">
              {#if preview}
                <img src={preview} alt={s.name} loading="lazy" />
              {:else}
                <span class="noimg">no preview</span>
              {/if}
            </div>
            <div class="cap">
              <span class="nm">{s.name}</span>
              {#if s.keys}<span class="keys muted">{s.keys}</span>{/if}
            </div>
          </button>
        {/each}
      </div>
    {/if}

    {#if error}<div class="err mono">! {error}</div>{/if}
  {/if}
</div>

<style>
  .gallery {
    display: block;
  }
  .toggle {
    width: 100%;
    display: flex;
    justify-content: space-between;
    align-items: center;
    background: var(--bg2);
  }
  .chev {
    color: var(--fg3);
  }
  .note {
    font-size: 12px;
    padding: 8px 2px;
    line-height: 1.4;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 6px;
    margin-top: 8px;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: 0;
    padding: 0;
    background: var(--bg0);
    border: 1px solid var(--line);
    text-align: left;
    overflow: hidden;
  }
  .card.active {
    border-color: var(--accent-bright);
  }
  .thumb {
    aspect-ratio: 16 / 9;
    background: var(--bg2);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    border-bottom: 1px solid var(--line-soft);
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .noimg {
    font-size: 11px;
    color: var(--fg4);
  }
  .cap {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 6px;
    padding: 5px 7px;
  }
  .nm {
    font-size: 12px;
    color: var(--fg2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .keys {
    font-size: 10px;
    flex-shrink: 0;
  }
  .err {
    color: var(--danger-bright);
    font-size: 12px;
    padding-top: 6px;
  }
</style>
