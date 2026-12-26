<script>
  import { validateFile, slotExt } from '$lib/validate.js';

  let { kind, file = $bindable(null), title, badge = '', onfile, onbrowse, children } = $props();

  let dragging = $state(false);
  let error = $state('');
  let input;

  const ext = slotExt(kind);

  function humanSize(n) {
    if (n < 1024) return `${n} B`;
    if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
    return `${(n / 1024 / 1024).toFixed(1)} MB`;
  }

  async function accept(f) {
    error = '';
    const res = await validateFile(kind, f);
    if (!res.ok) {
      error = res.error ?? 'invalid file';
      return;
    }
    file = f;
    onfile?.(f);
  }

  function onInput(e) {
    const f = e.currentTarget.files?.[0];
    if (f) accept(f);
    e.currentTarget.value = '';
  }

  function onDrop(e) {
    e.preventDefault();
    dragging = false;
    const f = e.dataTransfer?.files?.[0];
    if (f) accept(f);
  }

  function clear() {
    file = null;
    error = '';
    onfile?.(null);
  }

  // `onbrowse` replaces the browser's file dialog and answers with a file or null.
  async function browse() {
    if (!onbrowse) {
      input?.click();
      return;
    }
    error = '';
    try {
      const f = await onbrowse();
      if (!f) return;
      file = f;
      onfile?.(f);
    } catch (e) {
      error = e?.message ?? String(e);
    }
  }

  function onKey(e) {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      browse();
    }
  }
</script>

<div class="dropper" class:error={!!error}>
  <div class="label">
    <span class="title">{title}</span>
    {#if badge}<span class="badge">{badge}</span>{/if}
  </div>

  <div
    class="zone"
    class:filled={!!file}
    class:dragging
    role="button"
    tabindex="0"
    aria-label={`choose ${ext} file`}
    onclick={browse}
    onkeydown={onKey}
    ondragover={(e) => {
      e.preventDefault();
      dragging = true;
    }}
    ondragleave={() => (dragging = false)}
    ondrop={onDrop}
  >
    {#if file}
      <span class="name" title={file.name}>{file.name}</span>
      <span class="meta muted">{humanSize(file.size)}</span>
      <button
        class="x"
        title="remove"
        aria-label="remove file"
        onclick={(e) => {
          e.stopPropagation();
          clear();
        }}>✕</button
      >
    {:else}
      <span class="cta">drop {ext} here or click</span>
    {/if}
  </div>

  {#if error}<div class="err mono">! {error}</div>{/if}

  {#if children}
    <div class="extra">{@render children()}</div>
  {/if}

  <input bind:this={input} type="file" accept={ext} onchange={onInput} tabindex="-1" hidden />
</div>

<style>
  .dropper {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .label {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  .title {
    font-weight: 700;
    color: var(--fg1);
  }
  .badge {
    font-size: 11px;
    color: var(--accent-bright);
    font-weight: 700;
  }
  .zone {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 52px;
    padding: 10px 14px;
    cursor: pointer;
    border: 1px dashed var(--line);
    background: var(--bg1);
    transition: border-color 90ms linear, background 90ms linear;
  }
  .zone:hover {
    border-color: var(--accent);
  }
  .zone.dragging {
    border-color: var(--accent);
    border-style: solid;
    background: var(--bg2);
  }
  .zone.filled {
    border-style: solid;
    border-color: var(--line);
  }
  .error .zone {
    border-color: var(--danger);
  }
  .cta {
    color: var(--fg3);
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 1;
    color: var(--fg1);
    font-weight: 700;
  }
  .meta {
    font-size: 12px;
    flex-shrink: 0;
  }
  .x {
    padding: 3px 8px;
    line-height: 1;
    flex-shrink: 0;
  }
  .x:hover {
    background: var(--danger);
    color: var(--accent-ink);
    border-color: var(--danger);
  }
  .err {
    color: var(--danger-bright);
    font-size: 12px;
  }
  .extra {
    margin-top: 2px;
  }
</style>
