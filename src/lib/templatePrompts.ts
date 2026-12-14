import type { TabChainOutcome } from "./ipc";

export interface PendingTemplatePromptRequest {
  title?: string;
  fields: string[];
  initialValues: Record<string, string>;
  onSubmit: (inputs: Record<string, string>) => Promise<void> | void;
  onCancel?: () => void;
}

const MAX_REMEMBERED_PROMPTS = 64;
const rememberedPromptValues = new Map<string, string>();
const SENSITIVE_FIELD_RE =
  /(?:parola|şifre|sifre|password|secret|token|pin|otp|key|anahtar|iban|tc\b|kimlik|card|kart|cvv|ssn|hesap)/i;

export function isSensitivePromptField(field: string): boolean {
  return SENSITIVE_FIELD_RE.test(field);
}

export function clearRememberedTemplatePrompts(): void {
  rememberedPromptValues.clear();
}

export function rememberTemplatePromptValues(
  fields: string[],
  values: Record<string, string>,
): void {
  for (const field of fields) {
    if (isSensitivePromptField(field)) continue;
    const val = (values[field] ?? "").trim();
    if (!val) continue;
    rememberedPromptValues.delete(field);
    rememberedPromptValues.set(field, val);
    while (rememberedPromptValues.size > MAX_REMEMBERED_PROMPTS) {
      const oldest = rememberedPromptValues.keys().next().value;
      if (oldest === undefined) break;
      rememberedPromptValues.delete(oldest);
    }
  }
}

export function prefillTemplatePromptValues(fields: string[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const field of fields) {
    out[field] = rememberedPromptValues.get(field) ?? "";
  }
  return out;
}

export function formatTabChainOutcomeMessage(
  outcome: TabChainOutcome,
  translate: (
    key: "hud.tabChainDone" | "hud.tabChainPartial",
    params: Record<string, string | number>,
  ) => string,
): string {
  if (outcome.completedAll) {
    return translate("hud.tabChainDone", {
      n: outcome.stepsExecuted,
      total: outcome.totalSteps,
    });
  }
  return translate("hud.tabChainPartial", {
    n: outcome.stepsExecuted,
    total: outcome.totalSteps,
    reason: outcome.abortedReason || outcome.pasteOutcome?.message || "aborted",
  });
}
