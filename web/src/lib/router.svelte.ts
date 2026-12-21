// Minimal hash router: #/ (loops), #/new, #/loops/<id>.

export type Tab = "iterations" | "plan" | "settings";
export type Route = { page: "list" } | { page: "new" } | { page: "loop"; id: string; tab: Tab };

function parse(hash: string): Route {
  const path = hash.replace(/^#/, "") || "/";
  const m = path.match(/^\/loops\/([^/]+)(?:\/(iterations|plan|settings))?$/);
  if (m) return { page: "loop", id: decodeURIComponent(m[1]), tab: (m[2] as Tab) ?? "iterations" };
  if (path === "/new") return { page: "new" };
  return { page: "list" };
}

export const router = $state({ route: parse(location.hash) });

window.addEventListener("hashchange", () => {
  const prev = router.route;
  router.route = parse(location.hash);
  // Switching tabs within a loop keeps the scroll position.
  if (!(prev.page === "loop" && router.route.page === "loop" && prev.id === router.route.id)) window.scrollTo(0, 0);
});

export function go(path: string) {
  location.hash = path;
}
