<script>
  let { value = null, label = '' } = $props();

  let pct = $derived(value == null ? null : Math.round(Math.max(0, Math.min(1, value)) * 100));
</script>

<div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={pct ?? undefined}>
  <div class="track">
    {#if pct == null}
      <div class="fill indeterminate"></div>
    {:else}
      <div class="fill" style="width:{pct}%"></div>
    {/if}
  </div>
  <div class="readout mono">
    <span>{label}</span>
    <span>{pct == null ? '· · ·' : pct + '%'}</span>
  </div>
</div>

<style>
  .bar {
    display: block;
    width: 100%;
  }
  .track {
    height: 12px;
    background: var(--inset);
    border: 1px solid var(--line);
    overflow: hidden;
  }
  .fill {
    height: 100%;
    background: var(--accent);
    transition: width 120ms linear;
  }
  .fill.indeterminate {
    width: 34%;
    background: var(--accent);
    animation: slide 900ms linear infinite;
  }
  @keyframes slide {
    from {
      margin-left: -34%;
    }
    to {
      margin-left: 100%;
    }
  }
  .readout {
    display: flex;
    justify-content: space-between;
    font-size: 11px;
    color: var(--fg3);
    margin-top: 3px;
    letter-spacing: 0.03em;
  }
  @media (prefers-reduced-motion: reduce) {
    .fill.indeterminate {
      animation: none;
      margin-left: 0;
      width: 100%;
      opacity: 0.6;
    }
  }
</style>
