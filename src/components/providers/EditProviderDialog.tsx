import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Notice } from "@/components/ui/notice";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import { FullScreenPanel } from "@/components/common/FullScreenPanel";
import type { Provider } from "@/types";
import type { AppMode } from "@/types/proxy";
import {
  ProviderForm,
  type ProviderFormValues,
} from "@/components/providers/forms/ProviderForm";
import { AuthSettingsPanel } from "@/components/providers/AuthSettingsPanel";
import {
  openclawApi,
  providersApi,
  vscodeApi,
  type AppId,
  type AuthCenterTarget,
} from "@/lib/api";
import type {
  CloudRelayEditScope,
  EditorConflictPolicy,
  ProviderEditorSave,
  ProviderEditorView,
} from "@/lib/api/providers";
import { useLiveEditConflict } from "@/components/providers/LiveEditConflictDialog";
import { toastEditorViewFailed } from "@/components/providers/forms/hooks/useDraftEditorProjection";
import { appHas } from "@/config/appSpecs";
import { neutralProviderLink } from "@/utils/providerLinks";

interface EditProviderDialogProps {
  open: boolean;
  provider: Provider | null;
  onOpenChange: (open: boolean) => void;
  onSubmit: (
    payload: {
      provider: Provider;
      originalId?: string;
      editorSave?: ProviderEditorSave;
    },
    cursorApiKey?: string | null,
  ) => Promise<void> | void;
  appId: AppId;
  isProxyTakeover?: boolean; // 代理接管模式下不读取 live（避免显示被接管后的代理配置）
  /** 正在编辑的是当前生效的那家（切换式应用）：页头下提示保存后立即生效 */
  isCurrent?: boolean;
  /** 从供应商页哪一格打开的，见 ProviderForm 的同名参数 */
  modeView?: AppMode;
}

/** 直连时保存当前供应商会写进的配置文件 */
const LIVE_FILE: Partial<Record<AppId, string>> = {
  claude: "~/.claude/settings.json",
  codex: "~/.codex/config.toml",
  gemini: "~/.gemini/.env",
};
const SWITCH_APPS: AppId[] = [
  "claude",
  "codex",
  "gemini",
  "grokbuild",
  "claude-desktop",
];

const asRecord = (value: unknown): Record<string, unknown> | null =>
  typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;

interface LoadedEditor {
  token: number;
  settings?: Record<string, unknown>;
  view?: ProviderEditorView;
}

export function EditProviderDialog({
  open,
  provider,
  onOpenChange,
  onSubmit,
  appId,
  isProxyTakeover = false,
  isCurrent = false,
  modeView,
}: EditProviderDialogProps) {
  const { t } = useTranslation();
  // 表单用了聚合的简化布局：页头应用名后标「聚合模式」
  const [stackLayout, setStackLayout] = useState(false);
  const [authSettingsTarget, setAuthSettingsTarget] =
    useState<AuthCenterTarget | null>(null);

  useEffect(() => {
    setAuthSettingsTarget(null);
  }, [appId, open, provider?.id]);

  const formSessionSequence = useRef(0);
  const formSessionToken = useMemo(
    () => ++formSessionSequence.current,
    [appId, open, provider?.id],
  );
  const currentFormSessionToken = useRef(formSessionToken);
  currentFormSessionToken.current = formSessionToken;
  const { openedProvider, openedModeView, openedScope } = useMemo(() => {
    const mode = modeView ?? (isProxyTakeover ? "route" : "direct");
    const scope: CloudRelayEditScope =
      appHas(appId, "routeMode") && mode !== "direct" ? "route" : "direct";
    return {
      openedProvider: provider,
      openedModeView: modeView,
      openedScope: scope,
    };
  }, [formSessionToken]);
  const isCloudRelay = Boolean(openedProvider?.meta?.cloudrelay);
  const needsEditorView =
    appHas(appId, "editorView") || (isCloudRelay && appHas(appId, "routeMode"));
  const skipNativeRead =
    isCloudRelay || isProxyTakeover || appHas(appId, "manualSetup");
  // The host stays mounted between edits. A pending save from a closed form
  // must neither disable the next editor nor clear its own pending submission.
  const [formSubmittingState, setFormSubmittingState] = useState({
    token: formSessionToken,
    submitting: false,
  });
  const isFormSubmitting =
    formSubmittingState.token === formSessionToken &&
    formSubmittingState.submitting;
  const handleSubmittingChange = useCallback(
    (submitting: boolean) => {
      if (currentFormSessionToken.current === formSessionToken) {
        setFormSubmittingState({ token: formSessionToken, submitting });
      }
    },
    [formSessionToken],
  );
  const [formReadyState, setFormReadyState] = useState({
    token: formSessionToken,
    ready: !appHas(appId, "piFamily"),
  });
  const isFormReady =
    formReadyState.token === formSessionToken
      ? formReadyState.ready
      : !appHas(appId, "piFamily");
  const handleSubmitReadyChange = useCallback(
    (ready: boolean) => {
      if (currentFormSessionToken.current === formSessionToken) {
        setFormReadyState({ token: formSessionToken, ready });
      }
    },
    [formSessionToken],
  );

  const [loaded, setLoaded] = useState<LoadedEditor>();
  const openedEditor = loaded?.token === formSessionToken ? loaded : undefined;
  const editorView = openedEditor?.view;
  const formProvider = isCloudRelay
    ? (editorView?.cloudrelayProvider ?? openedProvider)
    : provider;
  const { submitWithConflictRetry, conflictDialog } =
    useLiveEditConflict(formSessionToken);

  const closeDialog = useCallback(() => {
    setAuthSettingsTarget(null);
    onOpenChange(false);
  }, [onOpenChange]);

  const handlePanelClose = useCallback(() => {
    if (authSettingsTarget) {
      setAuthSettingsTarget(null);
      return;
    }
    closeDialog();
  }, [authSettingsTarget, closeDialog]);

  useEffect(() => {
    const source = isCloudRelay ? openedProvider : provider;
    if (!open || !source) {
      setLoaded(undefined);
      return;
    }
    if (openedEditor) return;

    let cancelled = false;
    const finish = (
      settings?: Record<string, unknown>,
      view?: ProviderEditorView,
    ) => {
      if (!cancelled) setLoaded({ token: formSessionToken, settings, view });
    };
    const load = async () => {
      if (needsEditorView) {
        try {
          const view = await providersApi.getEditorView(
            appId,
            asRecord(source.settingsConfig) ?? {},
            source.category,
            source.id,
            appId === "codex" ? source.meta : undefined,
            isCloudRelay ? openedScope : undefined,
          );
          if (isCloudRelay && !view.cloudrelayProvider) finish();
          else finish(view.settings, view);
        } catch (error) {
          finish();
          if (!cancelled) toastEditorViewFailed(t, error);
        }
        return;
      }

      // CloudRelay stores a credential-free projection for additive clients.
      // Proxy takeover also displays the stored provider's own connection.
      if (skipNativeRead) {
        finish();
        return;
      }

      // OpenCode uses additive mode, while Pi's (and Oh My Pi's) native models
      // file is owned by its provider service. Neither has a per-provider generic
      // live snapshot that may replace the DB aggregate in this form.
      if (
        appId === "opencode" ||
        appId === "pi" ||
        appId === "mcode" ||
        appId === "kimi" ||
        appId === "dsh" ||
        appId === "omp" ||
        appId === "copilot" ||
        appId === "workbuddy" ||
        appId === "codebuddy" ||
        appId === "zcode"
      ) {
        finish();
        return;
      }

      if (appId === "openclaw") {
        try {
          finish(
            asRecord(await openclawApi.getLiveProvider(source.id)) ?? undefined,
          );
        } catch {
          finish();
        }
        return;
      }

      try {
        const currentId = await providersApi.getCurrent(appId);
        const live =
          source.id === currentId && !cancelled
            ? asRecord(await vscodeApi.getLiveProviderSettings(appId))
            : null;
        finish(live ?? undefined);
      } catch {
        finish();
      }
    };
    void load();
    return () => {
      cancelled = true;
    };
    // Reload only for a new session; provider list refreshes must not reset the draft.
  }, [formSessionToken, openedEditor, skipNativeRead, needsEditorView]);

  const initialSettingsConfig = useMemo(
    () =>
      openedEditor?.settings ?? asRecord(formProvider?.settingsConfig) ?? {},
    [openedEditor?.settings, formProvider?.settingsConfig],
  ); // 只依赖表单初始化所需字段，不依赖整个 provider

  // 固定 initialData，防止 provider 对象更新时重置表单
  const initialData = useMemo(() => {
    if (!formProvider) return null;
    return {
      name: formProvider.name,
      notes: formProvider.notes,
      websiteUrl:
        formProvider.websiteUrl && neutralProviderLink(formProvider.websiteUrl),
      settingsConfig: initialSettingsConfig,
      category: formProvider.category,
      meta: formProvider.meta,
      icon: formProvider.icon,
      iconColor: formProvider.iconColor,
    };
  }, [
    open, // 修复：编辑保存后再次打开显示旧数据，依赖 open 确保每次打开时重新读取最新 provider 数据
    formProvider?.id,
    formProvider?.meta,
    initialSettingsConfig,
  ]);

  const handleSubmit = useCallback(
    async (values: ProviderFormValues, cursorApiKey?: string | null) => {
      if (!formProvider) return;

      // 注意：values.settingsConfig 已经是最终的配置字符串
      // ProviderForm 已经为不同的 app 类型（Claude/Codex/Gemini）正确组装了配置
      const parsedConfig = JSON.parse(values.settingsConfig) as Record<
        string,
        unknown
      >;
      const nextProviderId =
        !formProvider.meta?.cloudrelay &&
        (appId === "opencode" || appId === "openclaw" || appId === "pi") &&
        values.providerKey?.trim()
          ? values.providerKey.trim()
          : formProvider.id;
      const savedMeta = formProvider.meta;
      // Ordinary forms default connection flags even when the sender only edits a model.
      const meta = savedMeta?.cloudrelay
        ? {
            ...(values.meta ?? savedMeta),
            cloudrelay: savedMeta.cloudrelay,
            custom_endpoints: savedMeta.custom_endpoints,
            endpointAutoSelect: savedMeta.endpointAutoSelect,
            isFullUrl: savedMeta.isFullUrl,
            authKind: savedMeta.authKind,
            authBinding: savedMeta.authBinding,
            apiKeyField: savedMeta.apiKeyField,
            githubAccountId: savedMeta.githubAccountId,
            providerType: savedMeta.providerType,
          }
        : values.meta;

      const updatedProvider: Provider = {
        ...formProvider,
        id: nextProviderId,
        name: values.name.trim(),
        notes: values.notes?.trim() || undefined,
        websiteUrl: values.websiteUrl?.trim() || undefined,
        settingsConfig: parsedConfig,
        icon: values.icon?.trim() || undefined,
        iconColor: values.iconColor?.trim() || undefined,
        ...(values.presetCategory ? { category: values.presetCategory } : {}),
        // 保留或更新 meta 字段
        ...(meta ? { meta } : {}),
      };
      if (appHas(appId, "manualSetup") && !formProvider.meta?.cloudrelay) {
        await onSubmit(
          { provider: updatedProvider, originalId: formProvider.id },
          cursorApiKey ?? null,
        );
        if (currentFormSessionToken.current === formSessionToken) closeDialog();
        return;
      }

      const submit = async (onConflict: EditorConflictPolicy) => {
        await onSubmit({
          provider: updatedProvider,
          originalId: formProvider.id,
          ...(formProvider.meta?.cloudrelay
            ? {
                editorSave: {
                  base: editorView?.settings ?? formProvider.settingsConfig,
                  onConflict,
                  cloudrelayBase: formProvider,
                  cloudrelayScope: openedScope,
                  nativeModelId: values.nativeModelId,
                },
              }
            : editorView
              ? { editorSave: { base: editorView.settings, onConflict } }
              : {}),
        });
        if (currentFormSessionToken.current === formSessionToken) closeDialog();
      };
      await submitWithConflictRetry(submit);
    },
    [
      appId,
      onSubmit,
      closeDialog,
      formProvider,
      openedScope,
      editorView,
      submitWithConflictRetry,
      formSessionToken,
    ],
  );

  if (!provider || !initialData) {
    return null;
  }

  const waitingForEditorView = needsEditorView && !openedEditor;

  const liveFile = !isProxyTakeover ? LIVE_FILE[appId] : undefined;
  const currentNotice =
    isCurrent && SWITCH_APPS.includes(appId) ? (
      <Notice
        tone="neutral"
        title={
          liveFile ? (
            <>
              {t("provider.editCurrentNoticeFile")}{" "}
              <code className="font-mono text-caption">{liveFile}</code>
              {t("provider.editCurrentNoticeFileEnd")}
            </>
          ) : (
            t("provider.editCurrentNotice")
          )
        }
      />
    ) : null;

  return (
    <FullScreenPanel
      // Keep the list visible until the initial projection is ready.
      // Showing a loading page first causes a flash for fast local reads.
      isOpen={open && !waitingForEditorView}
      trackUnsavedChanges
      title={t("provider.editProviderNamed", {
        name: formProvider?.name ?? provider.name,
      })}
      subtitle={
        stackLayout
          ? t("provider.formSubtitleStack", {
              app: APP_DISPLAY_NAME[appId],
              defaultValue: "{{app}}（聚合模式）",
            })
          : APP_DISPLAY_NAME[appId]
      }
      backLabel={t("provider.backToList")}
      onClose={handlePanelClose}
      contentClassName={appId === "pi" ? "pb-0 pt-4" : "pt-4"}
      footer={
        <>
          <Button
            type="button"
            variant="neutral"
            size="regular"
            onClick={closeDialog}
          >
            {t("common.cancel")}
          </Button>
          <Button
            type="submit"
            form="provider-form"
            variant="solid"
            size="regular"
            disabled={isFormSubmitting || !isFormReady}
          >
            {isFormSubmitting && <Loader2 className="h-4 w-4 animate-spin" />}
            {t("common.save")}
          </Button>
        </>
      }
    >
      {currentNotice}
      {waitingForEditorView ? (
        <div className="py-12 text-center text-body text-fg-2">
          {t("common.loading")}
        </div>
      ) : (
        <ProviderForm
          key={formSessionToken}
          appId={appId}
          providerId={provider.id}
          submitLabel={t("common.save")}
          onSubmit={handleSubmit}
          onCancel={closeDialog}
          onManageAuthAccounts={setAuthSettingsTarget}
          onSubmittingChange={handleSubmittingChange}
          onSubmitReadyChange={handleSubmitReadyChange}
          initialData={initialData}
          showButtons={false}
          isProxyTakeover={isProxyTakeover}
          inactiveFields={editorView?.inactive}
          modeView={isCloudRelay ? openedModeView : modeView}
          onStackLayoutChange={setStackLayout}
        />
      )}
      {conflictDialog}
      <AuthSettingsPanel
        target={authSettingsTarget}
        onClose={() => setAuthSettingsTarget(null)}
      />
    </FullScreenPanel>
  );
}
