<script>
  import '../app.css';
  import { onMount } from 'svelte';
  import { base } from '$app/paths';
  import { desktop, detectDesktop } from '$lib/desktop.js';

  let { children } = $props();
  onMount(detectDesktop);
  const year = new Date().getFullYear();
</script>

<div class="app" class:fit={$desktop}>
  <main>{@render children()}</main>

  <footer>
    <div class="notices">
      <span class="dot" aria-hidden="true">●</span>
      {#if $desktop}
        <span>everything runs on this PC. videos are saved to <strong>{$desktop.outputDir}</strong></span>
      {:else}
        <span>your video is <strong>not stored</strong> on any server.</span>
        <span><strong>download everything</strong> before you leave.</span>
        <span>refresh would reset everything.</span>
      {/if}
    </div>
    <nav class="links">
      <a href="{base}/">home</a>
      <a href="{base}/contact">contact &amp; info</a>
      <span class="muted">© {year} mania2mp4</span>
    </nav>
  </footer>
</div>

<style>
  .app {
    min-height: 100vh;
    display: flex;
    flex-direction: column;
  }
  main {
    flex: 1;
    width: 100%;
    max-width: 1180px;
    margin: 0 auto;
    padding: 90px 10px 20px 32px;
  }
  /* The app window: the page always fits, only its content area may scroll. */
  .fit {
    height: 100vh;
  }
  .fit main {
    min-height: 0;
    overflow-y: auto;
    padding-top: 28px;
  }
  footer {
    border-top: 1px solid var(--line);
    background: var(--bg1);
  }
  .notices {
    max-width: 1180px;
    margin: 0 auto;
    padding: 10px 20px;
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    font-size: 12px;
    color: var(--fg2);
    border-bottom: 1px solid var(--line-soft);
  }
  .notices strong {
    color: var(--accent-bright);
    font-weight: 700;
  }
  .dot {
    color: var(--danger-bright);
    font-size: 9px;
  }
  .sep {
    color: var(--fg4);
  }
  .links {
    max-width: 1180px;
    margin: 0 auto;
    padding: 9px 20px;
    display: flex;
    gap: 16px;
    align-items: center;
    font-size: 12px;
  }
  .links .muted {
    margin-left: auto;
  }
  @media (max-width: 560px) {
    .links .muted {
      display: none;
    }
  }
</style>
