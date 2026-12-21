<script lang="ts">
  import { setToken } from "../lib/api.svelte";

  let token = $state("");
  let { onsaved }: { onsaved: () => void } = $props();

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!token.trim()) return;
    setToken(token);
    onsaved();
  }
</script>

<div class="backdrop">
  <form class="card card-body stack" onsubmit={submit}>
    <h2>API token required</h2>
    <p class="muted">
      This t3loop instance is protected by <code>api_token</code>. Enter it to continue; it is stored in this browser
      only.
    </p>
    <!-- svelte-ignore a11y_autofocus -->
    <input type="password" placeholder="API token" bind:value={token} autofocus />
    <div class="row" style="justify-content:flex-end">
      <button class="btn primary" type="submit" disabled={!token.trim()}>Continue</button>
    </div>
  </form>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 0.4);
    z-index: 10;
    padding: 1rem;
  }
  form {
    width: min(26rem, 100%);
  }
</style>
