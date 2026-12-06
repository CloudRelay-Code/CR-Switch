import { useCallback, useEffect, useState, type ReactNode } from "react";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  ArrowUpCircle,
  Download,
  Loader2,
  Play,
  RefreshCw,
  Undo2,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { HelpTip } from "@/components/ui/help-tip";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import { formatBytes } from "@/components/settings/BackupStorageSection";
import { isLinux } from "@/lib/platform";
import type { ClaudeDesktopStatus } from "@/lib/api/providers";
import type {
  DesktopAction,
  DesktopAppId,
  DesktopInstallation,
  DesktopOperation,
} from "@/lib/api/desktopApps";
import {
  codexDesktopApi,
  type CodexDesktopConnection,
} from "@/lib/api/codexDesktop";
import { AppRow } from "./AppRow";
import { isDesktopActionActive, type useDesktopApps } from "./useDesktopApps";

type Confirmation =
  | {
      action: "install" | "update";
      installationId: string | null;
      version: string;
    }
  | { action: "recover"; installationId: null; version: null };

const ACTIONS = {
  install: {
    label: "settings.toolInstall",
    confirm: "appsPage.desktop.confirmInstall",
    icon: Download,
  },
  update: {
    label: "settings.toolUpdate",
    confirm: "appsPage.desktop.confirmUpdate",
    icon: ArrowUpCircle,
  },
  recover: {
    label: "appsPage.desktop.recover",
    confirm: "appsPage.desktop.confirmRecovery",
    icon: Undo2,
  },
} satisfies Record<
  DesktopAction,
  { label: string; confirm: string; icon: typeof Download }
>;

function channelName(channel: string, t: TFunction): string {
  switch (channel) {
    case "claude-direct":
      return t("appsPage.desktop.directChannel");
    case "claude-store":
      return "Microsoft Store";
    case "codex-stable":
      return "OpenAI";
    case "legacy":
      return t("appsPage.desktop.legacyChannel");
    default:
      return channel;
  }
}

function OperationDetails({
  operation,
  name,
  checking,
}: {
  operation: DesktopOperation;
  name: string;
  checking: boolean;
}) {
  const { t } = useTranslation();
  const phase =
    operation.phase === "completed" && checking
      ? "rechecking"
      : operation.phase;
  const downloading = phase === "downloading";
  return (
    <div className="space-y-1 text-caption text-fg-2">
      <div role="status">{t(`appsPage.desktop.phase.${phase}`, { name })}</div>
      {downloading && (
        <div className="flex items-center gap-2">
          <progress
            className="h-1.5 w-28 accent-current"
            aria-label={t("appsPage.desktop.phase.downloading")}
            value={operation.total ? operation.received : undefined}
            max={operation.total ?? undefined}
          />
          <span className="font-mono tabular-nums">
            {formatBytes(operation.received)}
            {operation.total ? ` / ${formatBytes(operation.total)}` : ""}
          </span>
        </div>
      )}
      {operation.message && (
        <div className="break-words">{operation.message}</div>
      )}
    </div>
  );
}

function DesktopConfirmation({
  id,
  name,
  pending,
  installation,
  canConfirm,
  onCancel,
  onConfirm,
}: {
  id: DesktopAppId;
  name: string;
  pending: Confirmation;
  installation?: DesktopInstallation;
  canConfirm: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onCancel();
      }}
    >
      <DialogContent className="max-w-md">
        <DialogHeader>
          <DialogTitle>
            {t(ACTIONS[pending.action].confirm, { name })}
          </DialogTitle>
          <DialogDescription>
            {t(
              pending.action === "recover"
                ? "appsPage.desktop.recoveryNotice"
                : "appsPage.desktop.mirrorNotice",
            )}
          </DialogDescription>
        </DialogHeader>
        <div className="min-h-0 space-y-2 overflow-y-auto px-6 pb-2 text-body text-fg-2">
          {pending.action !== "recover" && (
            <div className="rounded-control border border-border bg-subtle px-3 py-2">
              <div className="flex items-baseline justify-between gap-2 text-fg-1">
                <span>{name}</span>
                <span className="font-mono">{pending.version}</span>
              </div>
              {installation && (
                <div className="mt-1 break-all text-caption">
                  {channelName(installation.channel, t)} ·{" "}
                  {installation.location}
                </div>
              )}
            </div>
          )}
          <p>{t("appsPage.desktop.permissionNotice")}</p>
          {pending.action !== "recover" && isLinux() && (
            <p>{t("appsPage.desktop.linuxDependencies")}</p>
          )}
          {pending.action !== "recover" &&
            isLinux() &&
            id === "claude-desktop" && <p>{t("appsPage.desktop.claudeApt")}</p>}
        </div>
        <DialogFooter>
          <Button variant="neutral" size="regular" onClick={onCancel}>
            {t("common.cancel")}
          </Button>
          <Button
            variant="solid"
            size="regular"
            disabled={!canConfirm}
            onClick={onConfirm}
          >
            {t(ACTIONS[pending.action].label)}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function CodexDesktopLaunch({
  installationId,
  disabled,
}: {
  installationId: string;
  disabled: boolean;
}) {
  const { t } = useTranslation();
  const [connection, setConnection] = useState<CodexDesktopConnection | null>(
    null,
  );
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const accept = useCallback(
    (next: CodexDesktopConnection) => {
      if (next?.installationId !== installationId) return;
      setConnection((previous) =>
        !previous || next.revision >= previous.revision ? next : previous,
      );
    },
    [installationId],
  );

  useEffect(() => {
    let live = true;
    const subscription = listen<CodexDesktopConnection>(
      "codex-desktop-connection",
      ({ payload }) => {
        if (live) accept(payload);
      },
    );
    void subscription
      .then(() => codexDesktopApi.getConnection(installationId))
      .then(
        (status) => {
          if (live) accept(status);
        },
        () => {},
      );
    return () => {
      live = false;
      void subscription.then(
        (unlisten) => unlisten(),
        () => {},
      );
    };
  }, [accept, installationId]);

  const start = async () => {
    setSubmitting(true);
    setError(null);
    try {
      accept(await codexDesktopApi.start(installationId));
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setSubmitting(false);
    }
  };
  const connecting = submitting || connection?.phase === "starting";
  return (
    <div className="grid justify-items-end gap-1">
      <Button
        variant="neutral"
        size="compact"
        disabled={disabled || connecting}
        aria-busy={connecting}
        onClick={() => void start()}
      >
        {connecting ? (
          <Loader2 className="h-3.5 w-3.5 animate-spin" />
        ) : (
          <Play className="h-3.5 w-3.5" />
        )}
        {t("appsPage.desktop.openWithCrs")}
      </Button>
      {connection && connection.phase !== "idle" && (
        <div
          role="status"
          className="max-w-72 text-right text-caption text-fg-2"
        >
          {t(`appsPage.desktop.connection.${connection.phase}`)}
          {connection.message && <div>{connection.message}</div>}
        </div>
      )}
      {error && (
        <div
          role="alert"
          className="max-w-72 text-right text-caption text-fg-2"
        >
          {error}
        </div>
      )}
    </div>
  );
}

interface DesktopAppRowProps {
  id: DesktopAppId;
  desktops: ReturnType<typeof useDesktopApps>;
  providerStatus?: ClaudeDesktopStatus;
  visibility?: ReactNode;
}

export function DesktopAppRow({
  id,
  desktops,
  providerStatus,
  visibility,
}: DesktopAppRowProps) {
  const { t } = useTranslation();
  const state = desktops.apps[id];
  const { status, operation } = state;
  const [selectedId, setSelectedId] = useState("");
  const [pending, setPending] = useState<Confirmation | null>(null);
  const installations = status?.installations ?? [];
  const multiple = installations.length > 1;
  const recoveryPending = Boolean(status?.recoveryPending);
  const showPicker = multiple && !recoveryPending;
  const active = isDesktopActionActive(operation);
  // An in-flight update owns one installation, even after the page is reopened.
  const targetId = active
    ? operation?.installationId
    : selectedId || operation?.installationId;
  const installation = multiple
    ? installations.find((item) => item.id === targetId)
    : installations[0];
  const userManaged = Boolean(
    installation && status?.userManaged?.includes(installation.id),
  );
  const name =
    id === "claude-desktop"
      ? APP_DISPLAY_NAME[id]
      : "ChatGPT Desktop (Codex App)";
  const target = installation
    ? status?.remoteVersions[installation.id]
    : status?.remoteVersion;
  const unavailable =
    installation && status?.unavailable.includes(installation.id);
  const localError = state.checkError || status?.localError;
  const mirrorError =
    status?.errorCode === "mirrorPackageUnavailable"
      ? t("appsPage.desktop.channelUnavailable")
      : status?.error;
  const busy =
    state.submitting ||
    active ||
    state.recheckingLocal ||
    (state.checking && !recoveryPending);
  let action: "install" | "update" | null = null;
  if (
    !userManaged &&
    status?.supported &&
    !localError &&
    target &&
    !unavailable
  ) {
    if (installation && status.updates.includes(installation.id))
      action = "update";
    if (!installations.length && !mirrorError) action = "install";
  }

  const intent: Confirmation | null = recoveryPending
    ? { action: "recover", installationId: null, version: null }
    : action && target
      ? { action, installationId: installation?.id ?? null, version: target }
      : null;

  let localVersion: ReactNode;
  if (installation) {
    localVersion = (
      <>
        <div className="break-all font-mono text-body font-medium tabular-nums text-fg-1">
          {installation.version ?? t("appsPage.desktop.versionUnknown")}
        </div>
        {installation.build && (
          <div>
            {t("appsPage.desktop.build", { build: installation.build })}
          </div>
        )}
      </>
    );
  } else if (multiple) {
    localVersion = t("appsPage.installsFound", { count: installations.length });
  } else if (localError) {
    localVersion = t("appsPage.desktop.localUnknown");
  } else if (!status) {
    localVersion = (
      <Loader2
        aria-label={t("common.loading")}
        className="inline h-3.5 w-3.5 animate-spin"
      />
    );
  } else if (!status.supported) {
    localVersion = t("appsPage.desktopUnsupported");
  } else {
    localVersion = t("common.notInstalled");
  }

  let availability: ReactNode;
  if (userManaged) {
    availability = t("appsPage.desktop.userManaged");
  } else if (recoveryPending) {
    availability = t("appsPage.desktop.recoveryRequired");
  } else if (status?.supported && !localError && (!multiple || installation)) {
    if (unavailable) {
      // A transient catalog error also marks this instance unavailable. Show its cause below.
      if (!mirrorError) availability = t("appsPage.desktop.channelUnavailable");
    } else if (action && target)
      availability = t("appsPage.newVersion", { version: target });
    else if (installation?.version && target)
      availability = t("appsPage.desktop.upToDate");
    else if (!target && !mirrorError && !state.checking)
      availability = t("appsPage.desktop.noRelease");
  } else if (status && !status.supported && installation) {
    availability = t("appsPage.desktopUnsupported");
  }

  const errors = [
    ...new Set(
      (userManaged
        ? [localError]
        : [localError, mirrorError, state.actionError]
      ).filter((error): error is string => Boolean(error)),
    ),
  ];
  let button: ReactNode;
  if (userManaged) {
    button = null;
  } else if (operation?.phase === "awaitingExit") {
    const continuing =
      state.submitting || state.continuingSequence === operation.sequence;
    button = (
      <Button
        variant="neutral"
        size="compact"
        aria-busy={continuing}
        disabled={continuing}
        onClick={() => void desktops.continueOperation(id)}
      >
        {continuing && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
        {t("appsPage.desktop.continue")}
      </Button>
    );
  } else if (active || state.submitting) {
    button = (
      <Loader2
        aria-label={t("common.loading")}
        className="h-3.5 w-3.5 animate-spin text-fg-3"
      />
    );
  } else if (intent) {
    const ActionIcon = ACTIONS[intent.action].icon;
    button = (
      <Button
        variant="neutral"
        size="compact"
        disabled={busy}
        onClick={() => setPending(intent)}
      >
        <ActionIcon className="h-3.5 w-3.5" />
        {t(ACTIONS[intent.action].label)}
      </Button>
    );
  } else if (
    errors.length ||
    unavailable ||
    (status?.supported && !target && !multiple && !state.checking)
  ) {
    button = (
      <Button
        variant="neutral"
        size="compact"
        disabled={state.checking}
        onClick={() => void desktops.refresh(id)}
      >
        <RefreshCw className="h-3.5 w-3.5" />
        {t("common.retry")}
      </Button>
    );
  }

  const showOperation =
    operation &&
    !userManaged &&
    (operation.phase !== "completed" ||
      state.recheckingLocal ||
      (installations.length > 0 && !localError)) &&
    (active ||
      !operation.installationId ||
      operation.installationId === installation?.id);

  return (
    <>
      <AppRow
        app={id === "claude-desktop" ? id : "codex"}
        desktopId={id}
        nested={id === "chatgpt-desktop"}
        badge="desktop"
        name={
          <span className="truncate" title={name}>
            {name}
          </span>
        }
        visibility={visibility}
        meta={
          (id === "claude-desktop" || isLinux() || installation) && (
            <>
              {id === "claude-desktop" && (
                <span className="inline-flex shrink-0 items-center gap-1">
                  {providerStatus &&
                    (providerStatus.supported
                      ? t(
                          providerStatus.configured
                            ? "appsPage.desktopConnected"
                            : "appsPage.desktopNotConnected",
                        )
                      : t("appsPage.desktop.configUnsupported"))}
                  <HelpTip title={name}>{t("appsPage.desktopHelp")}</HelpTip>
                </span>
              )}
              {id === "chatgpt-desktop" && isLinux() && (
                <span className="shrink-0">
                  {t("appsPage.desktop.linuxPreview")}
                </span>
              )}
              {installation && userManaged && !multiple && (
                <span className="shrink-0">
                  {channelName(installation.channel, t)}
                </span>
              )}
              {installation && (
                <span
                  className="min-w-0 truncate font-mono"
                  title={installation.location}
                >
                  {installation.location}
                </span>
              )}
            </>
          )
        }
        version={
          <div className="text-caption text-fg-2">
            {localVersion}
            {availability && <div>{availability}</div>}
          </div>
        }
        action={
          id === "chatgpt-desktop" && installation ? (
            <div className="flex flex-wrap items-start justify-end gap-2">
              <CodexDesktopLaunch
                key={installation.id}
                installationId={installation.id}
                disabled={Boolean(
                  localError || active || state.submitting || recoveryPending,
                )}
              />
              {button}
            </div>
          ) : (
            button
          )
        }
        footer={
          (showPicker || errors.length > 0 || showOperation) && (
            <div className="space-y-2">
              {showPicker && (
                <label className="grid w-full max-w-md gap-1 text-caption text-fg-2">
                  {t("appsPage.desktop.selectInstallation")}
                  <select
                    className="min-w-0 rounded-control border border-border bg-surface px-2 py-1 text-body text-fg-1"
                    value={installation?.id ?? ""}
                    onChange={(event) => setSelectedId(event.target.value)}
                    disabled={active || state.submitting}
                  >
                    <option value="">
                      {t("appsPage.desktop.selectInstallation")}
                    </option>
                    {installations.map((item) => (
                      <option key={item.id} value={item.id}>
                        {channelName(item.channel, t)} ·{" "}
                        {item.version ?? t("common.unknown")} · {item.location}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              {showOperation && (
                <OperationDetails
                  operation={operation}
                  name={name}
                  checking={state.recheckingLocal}
                />
              )}
              {errors.map((error) => (
                <p
                  key={error}
                  className="break-words text-caption text-warning-text"
                >
                  {error}
                </p>
              ))}
            </div>
          )
        }
      />
      {pending && !userManaged && (
        <DesktopConfirmation
          id={id}
          name={name}
          pending={pending}
          installation={installation}
          canConfirm={
            !busy &&
            intent?.action === pending.action &&
            intent.version === pending.version &&
            intent.installationId === pending.installationId
          }
          onCancel={() => setPending(null)}
          onConfirm={() => {
            setPending(null);
            void desktops.start(
              id,
              pending.action,
              pending.installationId,
              pending.version,
            );
          }}
        />
      )}
    </>
  );
}
