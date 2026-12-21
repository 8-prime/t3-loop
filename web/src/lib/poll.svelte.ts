/**
 * Load data now and then every `ms` while the component is mounted.
 * Returns reactive state plus a `reload()` for after mutations.
 */
export function poll<T>(load: () => Promise<T>, ms = 5000) {
  const s = $state({ data: null as T | null, error: null as string | null, loading: true });

  async function reload() {
    try {
      s.data = await load();
      s.error = null;
    } catch (e) {
      s.error = e instanceof Error ? e.message : String(e);
    } finally {
      s.loading = false;
    }
  }

  $effect(() => {
    reload();
    const t = setInterval(() => {
      if (document.visibilityState === "visible") reload();
    }, ms);
    return () => clearInterval(t);
  });

  return {
    get data() {
      return s.data;
    },
    get error() {
      return s.error;
    },
    get loading() {
      return s.loading;
    },
    reload,
  };
}
