<script>
  import { jobs, remove, cancel, retry, clearFinished } from '$lib/queue.js';
  import { jobAction } from '$lib/desktop.js';
  import ProgressBar from './ProgressBar.svelte';

  function humanSize(n) {
    if (!n) return '';
    if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
    return `${(n / 1024 / 1024).toFixed(1)} MB`;
  }

  const STATUS = {
    queued: 'queued',
    uploading: 'uploading',
    rendering: 'rendering',
    done: 'done',
    error: 'error',
    cancelled: 'cancelled'
  };

  let hasFinished = $derived($jobs.some((j) => ['done', 'error', 'cancelled'].includes(j.status)));
</script>

<section class="queue">
  <header>
    <h2>queue</h2>
    <span class="count muted">{$jobs.length}</span>
    {#if hasFinished}
      <button class="clear" onclick={clearFinished}>clear finished</button>
    {/if}
  </header>

  {#if $jobs.length > 0}
    <ol class="list">
      {#each $jobs as job, i (job.id)}
        <li class="job">
          <div class="row">
            <span class="num">#{i + 1}</span>
            <span class="name" title={job.name}>{job.name}</span>
            <span class="state" data-s={job.status}>{STATUS[job.status]}</span>
          </div>

          {#if job.status === 'uploading'}
            <ProgressBar value={job.progress} label="uploading" />
          {:else if job.status === 'rendering'}
            <ProgressBar value={job.progress} label="rendering" />
          {:else if job.status === 'error'}
            <div class="line danger mono">! {job.error}</div>
          {/if}

          {#each job.warnings ?? [] as warning}
            <div class="line muted">{warning}</div>
          {/each}
          {#if job.path}
            <div class="line muted mono">{job.path}{job.size ? ` · ${humanSize(job.size)}` : ''}</div>
          {/if}

          <div class="actions">
            {#if job.status === 'done' && job.path}
              <button class="dl" onclick={() => jobAction(job.renderId, 'open')}>▶ play</button>
              <button onclick={() => jobAction(job.renderId, 'reveal')}>show in folder</button>
              <button onclick={() => remove(job.id)}>remove</button>
            {:else if job.status === 'done'}
              <a class="btn dl" href={job.blobUrl} download={job.filename}>
                ↓ download{job.size ? ` · ${humanSize(job.size)}` : ''}
              </a>
              <button onclick={() => remove(job.id)}>remove</button>
            {:else if job.status === 'error' || job.status === 'cancelled'}
              <button onclick={() => retry(job.id)}>retry</button>
              <button onclick={() => remove(job.id)}>remove</button>
            {:else}
              <button onclick={() => cancel(job.id)}>cancel</button>
            {/if}
          </div>
        </li>
      {/each}
    </ol>
  {/if}
</section>

<style>
  .queue {
    display: flex;
    flex-direction: column;
  }
  header {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--line);
  }
  h2 {
    font-size: 15px;
  }
  .count {
    font-size: 13px;
  }
  .clear {
    margin-left: auto;
    padding: 3px 10px;
    font-size: 12px;
    font-weight: 400;
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .job {
    padding: 12px 0;
    border-bottom: 1px solid var(--line-soft);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .num {
    color: var(--accent-bright);
    font-weight: 700;
    flex-shrink: 0;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 1;
    color: var(--fg1);
  }
  .state {
    flex-shrink: 0;
    font-size: 12px;
    color: var(--fg3);
  }
  .state[data-s='done'] {
    color: var(--ok-bright);
  }
  .state[data-s='error'] {
    color: var(--danger-bright);
  }
  .state[data-s='rendering'],
  .state[data-s='uploading'] {
    color: var(--accent-bright);
  }
  .line {
    font-size: 12px;
    overflow-wrap: anywhere;
  }
  .danger {
    color: var(--danger-bright);
  }
  .actions {
    display: flex;
    gap: 8px;
  }
  .dl {
    color: var(--accent-ink);
    background: var(--accent);
    border-color: var(--accent);
  }
  .dl:hover {
    background: var(--accent-bright);
    border-color: var(--accent-bright);
  }
</style>
