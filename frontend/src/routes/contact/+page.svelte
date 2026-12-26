<script>
  import { base } from '$app/paths';
  import { desktop } from '$lib/desktop.js';
</script>

<svelte:head>
  <title>contact &amp; info — mania2mp4</title>
</svelte:head>

<div class="wrap">
  <a class="back" href="{base}/">← back</a>

  <h1>contact &amp; info</h1>

  <section class="panel note">
    <p>
      I'm not a ranked player or a competitive gamer, which means I only have a vague idea of
      what users actually want.
    </p>
    <p>
      So please let me know what you think — send me ideas for improvements, or report bugs.
      Any opinion is welcome, as long as it isn't spam.
    </p>
    <p>You can reach me at:</p>
    <ul class="reach">
      <li><span class="k">discord</span> <span class="mono">@qwertek</span></li>
      <li><span class="k">email</span> <a href="mailto:qwer@tek.computer">qwer@tek.computer</a></li>
    </ul>
    <p class="contribute">Or, even better — contribute yourself!</p>
  </section>

  <section class="panel info">
    <ul>
      {#if $desktop}
      <li>Rendering happens entirely on this PC; replays and skins are never uploaded.</li>
      {:else}
      <li>Your uploads and the rendered video are <strong>not stored</strong> on any server — the file is streamed back to you and then discarded.</li>
      <li><strong>Download everything</strong> you want to keep before you close the tab.</li>
      <li>Refreshing the page <strong>resets</strong> the queue and clears every result.</li>
      {/if}
      <li><a href="https://osu.ppy.sh/home/news/2016-04-20-meet-maria-osumanias-new-mascot"><strong>Maria</strong></a> on our main page is drawn by me (@qwertek). </li>
    </ul>
  </section>
</div>

<style>
  .wrap {
    max-width: 620px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .back {
    font-size: 12px;
    border-bottom: 0;
    color: var(--fg3);
    align-self: flex-start;
  }
  .back:hover {
    color: var(--accent-bright);
  }
  h1 {
    font-size: 22px;
  }
  h2 {
    font-size: 14px;
    margin-bottom: 8px;
  }
  .panel {
    padding: 16px;
    background: var(--bg1);
    border: 1px solid var(--line);
  }
  .note p {
    margin: 0 0 10px;
    line-height: 1.6;
    color: var(--fg2);
  }
  .reach {
    list-style: none;
    margin: 6px 0 12px;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .reach .k {
    display: inline-block;
    width: 72px;
    color: var(--fg4);
    text-transform: uppercase;
    font-size: 10px;
    letter-spacing: 0.06em;
  }
  .contribute {
    color: var(--accent-bright) !important;
    font-weight: 700;
    margin: 0 !important;
  }
  .info ul {
    margin: 0;
    padding-left: 18px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .info li {
    line-height: 1.55;
    color: var(--fg2);
  }
  .info strong {
    color: var(--accent-bright);
  }
</style>
