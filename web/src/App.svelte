<script lang="ts">
  import { api, auth } from "./lib/api.svelte";
  import { router } from "./lib/router.svelte";
  import type { Info } from "./lib/types";
  import LoopList from "./pages/LoopList.svelte";
  import NewLoop from "./pages/NewLoop.svelte";
  import LoopDetail from "./pages/LoopDetail.svelte";
  import TokenPrompt from "./components/TokenPrompt.svelte";

  let info = $state<Info | null>(null);
  // Bumped after entering a token so pages remount and refetch.
  let generation = $state(0);

  async function loadInfo() {
    try {
      info = await api.info();
    } catch {
      info = null;
    }
  }

  $effect(() => {
    loadInfo();
    const t = setInterval(loadInfo, 30000);
    return () => clearInterval(t);
  });
</script>

<header>
  <div class="container spread">
    <a class="brand" href="#/">
      <img src="/favicon.svg" alt="" width="22" height="22" />
      <span>t3loop</span>
    </a>
    <div class="row">
      {#if info}
        {#if info.t3_credential}
          <span class="pill green" title="Connected to {info.t3_url}"><span class="dot"></span>t3code connected</span>
        {:else}
          <a class="btn small primary" href={info.oauth_start}>Connect to t3code</a>
        {/if}
      {/if}
    </div>
  </div>
</header>

<main class="container">
  {#if info && !info.t3_credential}
    <div class="alert warn" style="margin-bottom:1rem">
      t3loop has no credential for t3code yet, so it can't start or settle threads.
      <a href={info.oauth_start}>Connect now</a> and approve access in t3code, or set <code>T3LOOP_T3_TOKEN</code>.
    </div>
  {/if}

  {#key generation}
    {#if router.route.page === "list"}
      <LoopList />
    {:else if router.route.page === "new"}
      <NewLoop />
    {:else if router.route.page === "loop"}
      {#key router.route.id}
        <LoopDetail id={router.route.id} tab={router.route.tab} />
      {/key}
    {/if}
  {/key}
</main>

<footer class="container muted small">
  {#if info}t3loop {info.version}{/if}
</footer>

{#if auth.needsToken}
  <TokenPrompt
    onsaved={() => {
      generation++;
      loadInfo();
    }}
  />
{/if}

<style>
  header {
    border-bottom: 1px solid var(--border);
    background: var(--surface);
    margin-bottom: 1.5rem;
  }
  header .container {
    height: 3.25rem;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    color: var(--text);
    font-weight: 650;
    font-size: 1.05rem;
  }
  .brand:hover {
    text-decoration: none;
  }
  main {
    padding-bottom: 2rem;
  }
  footer {
    padding: 1rem 1.25rem 2rem;
  }
</style>
