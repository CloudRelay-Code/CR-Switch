import { useState } from "react";
import { useTranslation } from "react-i18next";
import { APP_DISPLAY_NAME, AppGlyph } from "@/components/shell/AppGlyph";
import { Button } from "@/components/ui/button";
import { hasConsole, useCopy } from "@/lib/api/relayConsole";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";
import type { AppIdWith } from "@/config/appSpecs";
import { useCloudRelayExpiry } from "@/hooks/useCloudRelayExpiry";
import { isCloudRelayKeyRecommended } from "@/lib/cloudrelay/recommendations";
import type { Provider } from "@/types";
import { getRoutingReason } from "@/utils/routingReason";
import { useProviderKeys } from "./providerKeys";
import { KeyCreate } from "./console/Keys";
import { QuickSignIn } from "./CloudRelayLoginDialog";

export interface RelaySetup {
  status: CloudRelayStatus;
  login: () => void;
  quickLogin?: (generation: number, id: string) => Promise<unknown>;
  account: () => void;
  synchronize: () => Promise<CloudRelayStatus>;
}

type Client = AppIdWith<"routeMode">;

// Only the reconciled provider can be enabled. A key may have been removed,
// detached or edited since the last model compatibility snapshot.
export function findConnection(
  status: CloudRelayStatus,
  app: Client,
  providers: Record<string, Provider>,
  now: number,
  preferredId?: string,
) {
  if (status.phase !== "signedIn" || !status.account || !status.persistent)
    return;
  return status.keys
    .flatMap((key) => {
      const client = key.clients?.find((item) => item.appId === app);
      if (
        !client ||
        !key.providerId ||
        key.status !== "active" ||
        (key.expiresAt && !(Date.parse(key.expiresAt) > now))
      )
        return [];
      if (!client.compatible && client.reason !== "requiresRouting") return [];
      const provider = providers[key.providerId];
      const meta = provider?.meta?.cloudrelay;
      if (
        provider &&
        (!meta ||
          meta.detached ||
          (meta.activationDisabledReason &&
            meta.activationDisabledReason !== "requiresRouting"))
      )
        return [];
      const route =
        client.reason === "requiresRouting" ||
        meta?.activationDisabledReason === "requiresRouting";
      const rank =
        key.id === preferredId
          ? -1
          : (provider ? 0 : 3) +
            (route ? 2 : isCloudRelayKeyRecommended(key, app, now) ? 0 : 1);
      return [{ key, provider, route, rank }];
    })
    .sort((a, b) => a.rank - b.rank)[0];
}

export function CloudRelayStart({
  app,
  providers,
  setup,
  onUse,
  onRoute,
}: {
  app: Client;
  providers: Record<string, Provider>;
  setup: RelaySetup;
  onUse: (provider: Provider) => unknown;
  onRoute: (provider: Provider) => void;
}) {
  const c = useCopy();
  const relayKeys = useProviderKeys();
  const { t } = useTranslation();
  const { status, synchronize } = setup;
  const now = useCloudRelayExpiry(status.keys);
  const [preferredId, setPreferredId] = useState<string>();
  const [pending, setPending] = useState(false);
  const [failed, setFailed] = useState(false);
  const name = APP_DISPLAY_NAME[app];
  const empty = Object.keys(providers).length === 0;
  const choice = findConnection(status, app, providers, now, preferredId);
  const route =
    choice &&
    (choice.route ||
      (choice.provider && getRoutingReason(app, choice.provider, t)));
  const refresh = async () => {
    const next = await synchronize();
    if (
      next.error ||
      next.phase !== "signedIn" ||
      next.account?.id !== status.account?.id ||
      next.generation === status.generation
    )
      throw new Error("syncFailed");
  };
  const run = async (action: () => unknown) => {
    if (pending) return;
    setFailed(false);
    setPending(true);
    try {
      await action();
    } catch {
      setFailed(true);
    } finally {
      setPending(false);
    }
  };
  const button = (label: string, action: () => unknown) => (
    <Button
      variant="solid"
      size="regular"
      disabled={pending || status.syncing}
      onClick={() => void run(action)}
    >
      {pending || status.syncing ? c("正在准备…", "Preparing…") : label}
    </Button>
  );
  let hint, action;
  if (status.phase === "signedOut") {
    hint = c(
      "登录后自动查找可用配置，无需手动填写密钥。",
      "Sign in to find a connection without copying keys.",
    );
    action =
      setup.quickLogin && status.rememberedAccounts?.length ? (
        <QuickSignIn
          status={status}
          onSelect={setup.quickLogin}
          onMore={setup.login}
        />
      ) : (
        button(c("登录 CloudRelay", "Sign in to CloudRelay"), setup.login)
      );
  } else if (relayKeys && status.account && (empty || !choice?.provider)) {
    hint = hasConsole(status)
      ? c(
          "选一把现有密钥，或为这个应用新建一把。",
          "Choose a key or create one just for this app.",
        )
      : c(
          "选择已有的 CloudRelay 密钥，无需复制粘贴。",
          "Choose a CloudRelay key without copying it.",
        );
    action = button(c("选择密钥", "Choose key"), () => relayKeys.open());
  } else if (
    status.phase === "offline" ||
    status.error ||
    !status.synchronizedAt ||
    (choice && !choice.provider)
  ) {
    hint = c(
      "同步账号后，自动查找适合此应用的配置。",
      "Sync your account to find a compatible connection.",
    );
    action = button(c("同步 CloudRelay", "Sync CloudRelay"), refresh);
  } else if (!status.persistent) {
    hint = c(
      "请先解锁系统凭证存储，再同步账号。",
      "Unlock your credential store, then sync again.",
    );
    action = button(c("重新同步", "Sync again"), refresh);
  } else if (choice) {
    hint = route
      ? c(
          `使用「${choice.key.name}」，连接期间需保持 CR-Switch 运行。`,
          `Use ${choice.key.name} with CR-Switch running.`,
        )
      : c(
          `使用「${choice.key.name}」直接连接，无需复制密钥。`,
          `Connect directly with ${choice.key.name}. No copying required.`,
        );
    action = button(
      relayKeys
        ? route
          ? c("下一步", "Next")
          : c("使用此密钥", "Use this key")
        : c("使用 CloudRelay", "Use CloudRelay"),
      () => (route ? onRoute(choice.provider) : onUse(choice.provider)),
    );
  } else if (
    hasConsole(status) &&
    !status.keys.some((key) =>
      key.clients?.some(
        (client) =>
          client.appId === app &&
          (client.compatible ||
            client.reason === "modelCatalogUnavailable" ||
            client.reason === "requiresRouting"),
      ),
    )
  ) {
    hint = c(
      `为 ${name} 创建专用密钥，系统会帮你选好线路。`,
      `Create a key for ${name} with a suggested connection.`,
    );
    action = (
      <KeyCreate
        status={status}
        forApp={app}
        navigate={setup.account}
        refresh={refresh}
        onCreated={(id) => setPreferredId(id)}
      />
    );
  } else {
    hint = c(
      "当前账号没有能直接启用的配置。",
      "No connection is ready for this account.",
    );
    action = button(
      c("检查 CloudRelay 账号", "Check CloudRelay account"),
      setup.account,
    );
  }
  return (
    <div
      className={
        empty
          ? "flex flex-col items-center gap-3 text-center"
          : "flex flex-wrap items-center gap-3 border-b border-border pb-3"
      }
    >
      {empty && <AppGlyph app={app} size={38} />}
      <div className="min-w-0 flex-1 space-y-1">
        <h2 className="text-section text-fg-1">
          {c(`连接 ${name}`, `Connect ${name}`)}
        </h2>
        <p className="break-words text-body text-fg-2">{hint}</p>
        {failed && (
          <p role="alert" className="text-body text-danger-text">
            {c(
              "未能更新连接，请重试。",
              "Could not update your connection. Try again.",
            )}
          </p>
        )}
      </div>
      {relayKeys && choice?.provider && !empty && (
        <Button
          variant="neutral"
          type="button"
          disabled={pending || status.syncing}
          onClick={() => relayKeys.open({ keyId: choice.key.id })}
        >
          {c("选择密钥", "Choose key")}
        </Button>
      )}
      {action}
    </div>
  );
}
