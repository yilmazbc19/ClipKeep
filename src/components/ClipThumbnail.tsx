import { createEffect, createSignal, onCleanup, Show } from "solid-js";
import { t } from "../lib/i18n";
import { getCachedClipThumbnail, loadClipThumbnail } from "../lib/thumbnailCache";

export interface ClipThumbnailProps {
  clipId: string;
  hasThumbnail?: boolean;
  blurred?: boolean;
  variant?: "studio" | "mini" | "expanded";
}

export function ClipThumbnail(props: ClipThumbnailProps) {
  const [src, setSrc] = createSignal<string | null>(null);

  createEffect(() => {
    const id = props.clipId;
    if (!props.hasThumbnail || !id) {
      setSrc(null);
      return;
    }

    const cached = getCachedClipThumbnail(id);
    if (cached) {
      setSrc(cached);
      return;
    }

    setSrc(null);
    let active = true;
    onCleanup(() => {
      active = false;
    });

    void loadClipThumbnail(id).then((url) => {
      if (active) {
        setSrc(url);
      }
    });
  });

  return (
    <Show when={src()}>
      {(url) => (
        <img
          src={url()}
          alt={t("clip.thumbnailAlt")}
          loading="lazy"
          decoding="async"
          class={`clip-thumb clip-thumb-${props.variant ?? "studio"}${props.blurred ? " is-blurred" : ""}`}
          onError={() => setSrc(null)}
        />
      )}
    </Show>
  );
}
