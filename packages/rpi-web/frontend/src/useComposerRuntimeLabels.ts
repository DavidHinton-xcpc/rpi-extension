import { useEffect, useState } from "react";
import type { ModelDescriptor, RuntimeState } from "./api";

interface RuntimeLabels {
  sessionId: string;
  provider?: string | null;
  modelId?: string | null;
  modelName?: string;
  thinkingLevel?: string | null;
}

const storageKey = "rpi-web-composer-runtime-labels";

function readLabels(): RuntimeLabels | null {
  try {
    const value = JSON.parse(sessionStorage.getItem(storageKey) ?? "null");
    if (typeof value?.sessionId !== "string") return null;
    return {
      sessionId: value.sessionId,
      provider: typeof value.provider === "string" ? value.provider : null,
      modelId: typeof value.modelId === "string" ? value.modelId : null,
      modelName:
        typeof value.modelName === "string" ? value.modelName : undefined,
      thinkingLevel:
        typeof value.thinkingLevel === "string" ? value.thinkingLevel : null,
    };
  } catch {
    return null;
  }
}

// Keep the last confirmed labels for this tab while a reload or resync fetches
// fresh runtime state. The cache only feeds the two trigger labels.
export function useComposerRuntimeLabels(
  sessionId: string,
  runtime: RuntimeState | null,
  models: ModelDescriptor[],
) {
  const [last, setLast] = useState(readLabels);
  const cached = last?.sessionId === sessionId ? last : null;
  const { modelId, provider, thinkingLevel } = runtime ?? {};
  const modelName = modelId
    ? (models.find(
        (entry) => entry.id === modelId && entry.provider === provider,
      )?.name ??
      (cached?.modelId === modelId && cached.provider === provider
        ? cached.modelName
        : undefined) ??
      modelId)
    : undefined;

  useEffect(() => {
    if (!sessionId || (modelId === undefined && thinkingLevel === undefined))
      return;
    const labels = { sessionId, provider, modelId, modelName, thinkingLevel };
    setLast(labels);
    try {
      sessionStorage.setItem(storageKey, JSON.stringify(labels));
    } catch {
      // The in-memory labels still cover reconnects when storage is unavailable.
    }
  }, [sessionId, provider, modelId, modelName, thinkingLevel]);

  return {
    modelName: modelId === undefined ? cached?.modelName : modelName,
    thinkingLevel:
      thinkingLevel === undefined ? cached?.thinkingLevel : thinkingLevel,
  };
}
