<script>
  // Skins installed in osu!; '' is the built-in theme.
  let { value = $bindable(''), skins, disabled = false } = $props();
</script>

<select bind:value {disabled} aria-label="installed skin">
  <option value="">built-in theme</option>
  {#each skins as name (name)}
    <option value={name}>{name}</option>
  {/each}
</select>
<div class="note">
  {#if disabled}
    using the .osk above — remove it to pick an installed skin.
  {:else if skins.length === 0}
    no osu! installation with skins was found on this computer.
  {:else}
    {skins.length} skins from your osu! folder — or drop an .osk above.
  {/if}
</div>

<style>
  select {
    width: 100%;
    padding: 8px 10px;
    font: inherit;
    color: var(--fg1);
    background: var(--bg2);
    border: 1px solid var(--line);
    border-radius: 0;
  }
  select:focus-visible {
    outline: 1px solid var(--accent);
  }
  select:disabled {
    color: var(--fg4);
  }
  .note {
    margin-top: 5px;
    font-size: 12px;
    color: var(--fg3);
  }
</style>
