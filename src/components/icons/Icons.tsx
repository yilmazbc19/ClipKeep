import type { JSX } from "solid-js";

export interface IconProps {
  size?: number;
  class?: string;
}

export const SF_SVG_PATHS: Record<string, string> = {
  clipboard:
    '<rect x="8" y="3" width="8" height="4" rx="1.5"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/>',
  mail: '<rect x="3" y="5" width="18" height="14" rx="3"/><path d="m3 7 9 6 9-6"/>',
  bank: '<path d="M3 10h18M5 10v8M9 10v8M15 10v8M19 10v8M2 20h20M12 3 2 8h20Z"/>',
  pin: '<path d="M12 21s-6-5.3-6-10a6 6 0 1 1 12 0c0 4.7-6 10-6 10Z"/><circle cx="12" cy="11" r="2.2"/>',
  bolt: '<path d="M13 2 4 14h7l-1 8 9-12h-7Z"/>',
  code: '<path d="m8 8-4 4 4 4M16 8l4 4-4 4M13.5 5l-3 14"/>',
  briefcase:
    '<rect x="3" y="7" width="18" height="13" rx="2.5"/><path d="M8 7V5a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>',
  lock: '<rect x="5" y="11" width="14" height="10" rx="2.5"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
  unlock:
    '<rect x="5" y="11" width="14" height="10" rx="2.5"/><path d="M8 11V7a4 4 0 0 1 7.6-1.6"/>',
  key: '<circle cx="8" cy="15" r="4"/><path d="m11 12 8-8M16 7l3 3"/>',
  sparkles:
    '<path d="M12 3l1.7 4.3L18 9l-4.3 1.7L12 15l-1.7-4.3L6 9l4.3-1.7Z"/><path d="M19 15l.8 2 2 .8-2 .8-.8 2-.8-2-2-.8 2-.8Z"/>',
  shield: '<path d="M12 2 4 5.5v6c0 5 3.4 9.2 8 10.5 4.6-1.3 8-5.5 8-10.5v-6Z"/>',
  eyeOff:
    '<path d="M3 3l18 18"/><path d="M10.6 10.6a2 2 0 0 0 2.8 2.8"/><path d="M9.9 5.1A10 10 0 0 1 21 12c-.7 1.3-1.7 2.5-2.8 3.4M6.6 6.6C4.7 8 3.4 9.9 3 12a10 10 0 0 0 11 6.7"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>',
  kanban:
    '<rect x="3" y="4" width="5" height="15" rx="1.5"/><rect x="10" y="4" width="4" height="10" rx="1.5"/><rect x="16" y="4" width="5" height="12" rx="1.5"/>',
  table: '<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M3 10h18M3 15h18M9 4v16"/>',
  user: '<circle cx="12" cy="8" r="4"/><path d="M4 20a8 8 0 0 1 16 0"/>',
  phone: '<rect x="7" y="2.5" width="10" height="19" rx="2.5"/><path d="M11 18h2"/>',
  settings:
    '<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.82 1 1.51 1H21a2 2 0 0 1 0 4h-.09c-.69 0-1.25.4-1.51 1Z"/>',
  history: '<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l3 2"/>',
  save: '<path d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2Z"/><path d="M17 21v-8H7v8M7 3v5h8"/>',
  closeX: '<path d="M18 6 6 18M6 6l12 12"/>',
  keyboard:
    '<rect x="2" y="6" width="20" height="12" rx="2.5"/><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M8 14h8"/>',
  trash: '<path d="M4 7h16M9 7V4h6v3M6 7l1 13a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-13"/>',
  note: '<path d="M6 3h9l4 4v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z"/><path d="M14 3v5h5M8 12h8M8 16h5"/>',
  ocr: '<path d="M4 8V5a1 1 0 0 1 1-1h3M16 4h3a1 1 0 0 1 1 1v3M20 16v3a1 1 0 0 1-1 1h-3M8 20H5a1 1 0 0 1-1-1v-3"/><path d="M8 12h8M12 8v8"/>',
  diff: '<path d="M9 6H5a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h4"/><path d="M15 6h4a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-4"/><path d="M12 3v18"/>',
  brush:
    '<path d="m14 4 6 6-9.5 9.5a2.1 2.1 0 0 1-3 0l-3-3a2.1 2.1 0 0 1 0-3Z"/><path d="m12 6 6 6"/>',
  file: '<path d="M6 3h8l5 5v12a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z"/><path d="M14 3v5h5"/>',
  check: '<path d="m5 12 4.5 4.5L19 7"/>',
  qr: '<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><path d="M14 14h3v3h-3zM18 18h3v3h-3z"/>',
  clock: '<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>',
  sunMoon:
    '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>',
  edit: '<path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 1 1 3 3L7 19l-4 1 1-4Z"/>',
  copy: '<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>',
  star: '<polygon points="12 2 15.1 8.3 22 9.3 17 14.1 18.2 21 12 17.8 5.8 21 7 14.1 2 9.3 8.9 8.3 12 2"/>',
  undo: '<path d="M3 7v6h6"/><path d="M21 17a9 9 0 0 0-9-9 9 9 0 0 0-6 2.3L3 13"/>',
  redo: '<path d="M21 7v6h-6"/><path d="M3 17a9 9 0 0 1 9-9 9 9 0 0 1 6 2.3l3 2.7"/>',
  dice: '<rect x="3" y="3" width="18" height="18" rx="4"/><circle cx="8.5" cy="8.5" r="1.2"/><circle cx="15.5" cy="8.5" r="1.2"/><circle cx="12" cy="12" r="1.2"/><circle cx="8.5" cy="15.5" r="1.2"/><circle cx="15.5" cy="15.5" r="1.2"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  eye: '<path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z"/><circle cx="12" cy="12" r="3"/>',
  folder: '<path d="M3 6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/>',
  pinTop: '<path d="M12 17v5M9 11l-2 4h10l-2-4V6h1V4H8v2h1Z"/>',
  link: '<path d="M10 13a5 5 0 0 0 7.5.5l2.5-2.5a5 5 0 0 0-7-7L11.5 5.5"/><path d="M14 11a5 5 0 0 0-7.5-.5L4 13a5 5 0 0 0 7 7l1.5-1.5"/>',
  chevronLeft: '<path d="m15 18-6-6 6-6"/>',
  chevronRight: '<path d="m9 18 6-6-6-6"/>',
  chevronDown: '<path d="m6 9 6 6 6-6"/>',
  more: '<circle cx="6" cy="12" r="1.4"/><circle cx="12" cy="12" r="1.4"/><circle cx="18" cy="12" r="1.4"/>',
  filter: '<path d="M3 6h18M7 12h10M10 18h4"/>',
  grip: '<circle cx="9" cy="6" r="1.2"/><circle cx="15" cy="6" r="1.2"/><circle cx="9" cy="12" r="1.2"/><circle cx="15" cy="12" r="1.2"/><circle cx="9" cy="18" r="1.2"/><circle cx="15" cy="18" r="1.2"/>',
  arrowUp: '<path d="m18 15-6-6-6 6"/>',
  arrowDown: '<path d="m6 9 6 6 6-6"/>',
  tag: '<path d="M12 2H2v10l9.3 9.3a2.4 2.4 0 0 0 3.4 0l6.6-6.6a2.4 2.4 0 0 0 0-3.4Z"/><circle cx="7" cy="7" r="1.3"/>',
  download: '<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3"/>',
  upload: '<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M17 8l-5-5-5 5M12 3v12"/>',
  scissors:
    '<circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M20 4 8.12 15.88M14.47 14.48 20 20M8.12 8.12 12 12"/>',
};

export type ToneKind = "blue" | "green" | "orange" | "red" | "purple" | "indigo" | "teal" | "slate";

export function SfIcon(props: { name: string; size?: number; class?: string }): JSX.Element {
  const sz = () => props.size ?? 15;
  const path = () => SF_SVG_PATHS[props.name] ?? SF_SVG_PATHS.note;
  return (
    <svg
      class={`sf-icon ${props.class ?? ""}`}
      width={sz()}
      height={sz()}
      viewBox="0 0 24 24"
      aria-hidden="true"
      innerHTML={path()}
    />
  );
}

export function SquircleIcon(props: {
  name: string;
  tone?: ToneKind | string;
  large?: boolean;
}): JSX.Element {
  return (
    <span class={`sf-squircle ${props.tone ?? "blue"}${props.large ? " lg" : ""}`}>
      <SfIcon name={props.name} size={props.large ? 22 : 15} />
    </span>
  );
}

export function PinIcon(p: IconProps) {
  return <SfIcon name="pinTop" size={p.size} class={p.class} />;
}
export function LockIcon(p: IconProps) {
  return <SfIcon name="lock" size={p.size} class={p.class} />;
}
export function UnlockIcon(p: IconProps) {
  return <SfIcon name="unlock" size={p.size} class={p.class} />;
}
export function Key2faIcon(p: IconProps) {
  return <SfIcon name="key" size={p.size} class={p.class} />;
}
export function NoteIcon(p: IconProps) {
  return <SfIcon name="note" size={p.size} class={p.class} />;
}
export function SearchIcon(p: IconProps) {
  return <SfIcon name="search" size={p.size} class={p.class} />;
}
export function PasteIcon(p: IconProps) {
  return <SfIcon name="clipboard" size={p.size} class={p.class} />;
}
export function TabSeqIcon(p: IconProps) {
  return <SfIcon name="bolt" size={p.size} class={p.class} />;
}
export function QrCodeIcon(p: IconProps) {
  return <SfIcon name="qr" size={p.size} class={p.class} />;
}
export function FolderIcon(p: IconProps) {
  return <SfIcon name="folder" size={p.size} class={p.class} />;
}
export function CheckIcon(p: IconProps) {
  return <SfIcon name="check" size={p.size} class={p.class} />;
}
export function TrashIcon(p: IconProps) {
  return <SfIcon name="trash" size={p.size} class={p.class} />;
}
export function MoreIcon(p: IconProps) {
  return <SfIcon name="more" size={p.size} class={p.class} />;
}
export function PlusIcon(p: IconProps) {
  return <SfIcon name="plus" size={p.size} class={p.class} />;
}
export function SunIcon(p: IconProps) {
  return <SfIcon name="sunMoon" size={p.size} class={p.class} />;
}
export function MoonIcon(p: IconProps) {
  return <SfIcon name="sunMoon" size={p.size} class={p.class} />;
}
export function ChevronLeftIcon(p: IconProps) {
  return <SfIcon name="chevronLeft" size={p.size} class={p.class} />;
}
export function ChevronRightIcon(p: IconProps) {
  return <SfIcon name="chevronRight" size={p.size} class={p.class} />;
}
export function SparklesIcon(p: IconProps) {
  return <SfIcon name="sparkles" size={p.size} class={p.class} />;
}
export function ClockIcon(p: IconProps) {
  return <SfIcon name="clock" size={p.size} class={p.class} />;
}
export function ShieldIcon(p: IconProps) {
  return <SfIcon name="shield" size={p.size} class={p.class} />;
}
export function ChevronDownIcon(p: IconProps) {
  return <SfIcon name="chevronDown" size={p.size} class={p.class} />;
}
export function EyeIcon(p: IconProps) {
  return <SfIcon name="eye" size={p.size} class={p.class} />;
}
export function CopyIcon(p: IconProps) {
  return <SfIcon name="copy" size={p.size} class={p.class} />;
}
export function WandIcon(p: IconProps) {
  return <SfIcon name="sparkles" size={p.size} class={p.class} />;
}
export function ScissorsIcon(p: IconProps) {
  return <SfIcon name="scissors" size={p.size} class={p.class} />;
}
export function UndoIcon(p: IconProps) {
  return <SfIcon name="undo" size={p.size} class={p.class} />;
}
export function CodeBracesIcon(p: IconProps) {
  return <SfIcon name="code" size={p.size} class={p.class} />;
}
