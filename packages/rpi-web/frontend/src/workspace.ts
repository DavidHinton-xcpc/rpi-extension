import type { Capabilities } from "./api";

/** Normalize legacy observers here. No UI control implicitly grants a route. */
export function workspaceFeatures(caps: Capabilities | null) {
  const attached = caps?.desktopAttached === true;
  const managed = attached && caps.workspaceAccessV1 === "manage";
  // A legacy attachment can expose unfiltered host flags. Require the
  // adapter's explicit managed grant and a matching transport advertisement.
  const features = managed ? caps.workspaceFeaturesV1 : undefined;
  const liveOnly = attached && !managed;
  const preview = attached && caps.workspaceAccessV1 === "preview";
  const actions = new Set(
    (caps?.supportedActions ?? []).filter((action) =>
      !liveOnly || (preview && ["files", "git_diff"].includes(action)),
    ),
  );
  return {
    attached,
    liveOnly,
    create: Boolean(caps) && !liveOnly,
    composer: !liveOnly && (!attached || caps.supportedCommands.includes("prompt")),
    speech: !liveOnly,
    diagnostics: !liveOnly,
    resources: !attached || features?.resourceCatalog === true,
    // Desktop owns restoration of a shared host's previous model and thinking level.
    restoreRuntime: !attached,
    actions,
    livePrompt: liveOnly && caps.desktopLivePrompt === true,
    images: !attached || actions.has("files"),
    projectManagement: attached
      ? features?.projectManagement === true
      : actions.has("session_organization"),
    createProject: actions.has("create_project") &&
      (!attached || features?.projectManagement === true),
    openFolder: !attached,
    sessionTags: !attached || features?.sessionTags === true,
    savedPreview: !attached || features?.savedPreview === true,
    toolStreams: !attached || features?.toolStreams === true,
    sessionPush: (!attached || features?.sessionPush === true) && caps?.sessionPush === true,
    sessionWebSocket: (!attached || features?.eventFrames === true) && caps?.sessionWebSocket === true,
  };
}
