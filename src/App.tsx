import { createMemo, lazy, Match, Suspense, Switch } from "solid-js";
import { resolveView } from "./lib/view";

const ManagerShell = lazy(() =>
  import("./windows/ManagerShell").then((m) => ({ default: m.ManagerShell })),
);
const PopupShell = lazy(() =>
  import("./windows/PopupShell").then((m) => ({ default: m.PopupShell })),
);
const QueueHudShell = lazy(() =>
  import("./windows/QueueHudShell").then((m) => ({ default: m.QueueHudShell })),
);
const SnippetPickerShell = lazy(() =>
  import("./windows/SnippetPickerShell").then((m) => ({ default: m.SnippetPickerShell })),
);

export default function App() {
  const view = createMemo(() => resolveView(window.location.search));

  return (
    <Suspense>
      <Switch fallback={<ManagerShell />}>
        <Match when={view() === "popup"}>
          <PopupShell />
        </Match>
        <Match when={view() === "queue_hud"}>
          <QueueHudShell />
        </Match>
        <Match when={view() === "snippet_picker"}>
          <SnippetPickerShell />
        </Match>
      </Switch>
    </Suspense>
  );
}
