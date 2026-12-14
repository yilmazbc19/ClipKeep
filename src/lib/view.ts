export type ViewName = "manager" | "popup" | "queue_hud" | "snippet_picker";

export function resolveView(search: string): ViewName {
  const param = new URLSearchParams(search).get("view");
  if (
    param === "popup" ||
    param === "queue_hud" ||
    param === "snippet_picker" ||
    param === "manager"
  ) {
    return param;
  }
  return "manager";
}
