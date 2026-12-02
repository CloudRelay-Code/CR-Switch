import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  useIsMutating,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import {
  Check,
  Copy,
  Loader2,
  Play,
  QrCode,
  RefreshCw,
  Square,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { renderSVG } from "uqr";
import {
  SettingsBlock,
  SettingsCard,
  SettingsRow,
} from "@/components/settings/SettingsLayout";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { mobileControlApi } from "@/lib/api/mobileControl";
import { copyText } from "@/lib/clipboard";

const statusKey = ["mobile-control", "status"] as const;
const commandKey = ["mobile-control", "command"] as const;
type Command = "start" | "stop" | "pair";

interface Pairing {
  token: string;
  code: string | null;
  expiresAt: number | null;
}

export function MobileControlSection() {
  const { t } = useTranslation();
  const client = useQueryClient();
  const busy = useIsMutating({ mutationKey: commandKey }) > 0;
  const [pairing, setPairing] = useState<Pairing | "expired" | null>(null);
  const status = useQuery({
    queryKey: statusKey,
    queryFn: async () => {
      try {
        return (await mobileControlApi.status()).running;
      } catch {
        throw new Error("Gateway status unavailable");
      }
    },
    enabled: !busy,
    retry: false,
    networkMode: "always",
    gcTime: 0,
    refetchInterval: 10_000,
    refetchOnWindowFocus: "always",
  });
  const running = status.isError ? undefined : status.data;
  useEffect(() => {
    if (running !== true) setPairing(null);
  }, [running]);

  const command = useMutation({
    mutationKey: commandKey,
    networkMode: "always",
    retry: false,
    gcTime: 0,
    mutationFn: async (action: Command) => {
      // Only the gateway status belongs in the shared query cache.
      await client.cancelQueries({ queryKey: statusKey });
      try {
        if (action === "pair") {
          const result = await mobileControlApi.pair();
          const expiresAt =
            result.expires_at === null ? null : Date.parse(result.expires_at);
          if (!result.pairing_token.trim() || Number.isNaN(expiresAt)) {
            throw new Error("Invalid pairing response");
          }
          const digits = result.code?.trim().match(/^(\d{4})[ -]?(\d{4})$/);
          setPairing(
            expiresAt !== null && expiresAt <= Date.now()
              ? "expired"
              : {
                  token: result.pairing_token,
                  code: digits ? `${digits[1]}-${digits[2]}` : null,
                  expiresAt,
                },
          );
        } else {
          const result = await (action === "start"
            ? mobileControlApi.start()
            : mobileControlApi.stop());
          client.setQueryData(statusKey, result.running);
          if (result.running !== (action === "start"))
            throw new Error("Gateway state mismatch");
        }
      } catch {
        // Native errors can contain private paths or pairing material.
        throw new Error("Gateway command failed");
      }
    },
  });

  function run(action: Command) {
    // The shared lock also covers leaving this section and immediately reopening it.
    if (client.isMutating({ mutationKey: commandKey }) > 0) return;
    setPairing(null);
    command.mutate(action);
  }
  const expire = useCallback((expired: Pairing) => {
    setPairing((current) => (current === expired ? "expired" : current));
  }, []);
  const pending = command.isPending ? command.variables : undefined;
  const gatewayAction = running ? "stop" : "start";
  const gatewayBusy = pending === "start" || pending === "stop";
  const GatewayIcon = gatewayBusy ? Loader2 : running ? Square : Play;
  let statusLabel = status.isError
    ? "statusFailed"
    : running === undefined
      ? "checking"
      : running
        ? "running"
        : "stopped";
  if (gatewayBusy) statusLabel = pending === "start" ? "starting" : "stopping";
  const commandError = command.isError && (
    <p role="alert" className="px-4 py-3 text-caption text-danger-text">
      {t(`settings.mobileControl.${command.variables}Failed`)}
    </p>
  );
  return (
    <>
      <SettingsBlock title={t("settings.mobileControl.gateway")}>
        <SettingsCard>
          <SettingsRow
            label={t("settings.mobileControl.gatewayStatus")}
            description={
              <span role="status" className="inline-flex items-center gap-1.5">
                <span
                  aria-hidden="true"
                  className={`h-1.5 w-1.5 rounded-full ${running ? "bg-success" : "bg-fg-3"}`}
                />
                {t(`settings.mobileControl.${statusLabel}`)}
              </span>
            }
            control={
              status.isError ? (
                <Button
                  variant="neutral"
                  size="compact"
                  disabled={busy || status.isFetching}
                  onClick={() => void status.refetch()}
                >
                  <RefreshCw aria-hidden="true" className="h-3.5 w-3.5" />
                  {t("common.retry")}
                </Button>
              ) : (
                <Button
                  variant={running ? "neutral" : "solid"}
                  size="compact"
                  disabled={busy || running === undefined}
                  onClick={() => run(gatewayAction)}
                >
                  <GatewayIcon
                    aria-hidden="true"
                    className={`h-3.5 w-3.5 ${gatewayBusy ? "motion-safe:animate-spin" : ""}`}
                  />
                  {t(`settings.mobileControl.${gatewayAction}`)}
                </Button>
              )
            }
          />
          {command.variables !== "pair" && commandError}
        </SettingsCard>
      </SettingsBlock>
      <SettingsBlock title={t("settings.mobileControl.phonePairing")}>
        <SettingsCard>
          <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
            <p
              role="status"
              className="min-w-0 flex-[1_1_12rem] text-body text-fg-2"
            >
              {t(
                `settings.mobileControl.${pairing === "expired" ? "expired" : running ? "scanHint" : "startFirst"}`,
              )}
            </p>
            <Button
              variant={running && !pairing ? "solid" : "neutral"}
              size="compact"
              disabled={!running || busy}
              aria-busy={pending === "pair"}
              onClick={() => run("pair")}
            >
              {pending === "pair" ? (
                <Loader2
                  aria-hidden="true"
                  className="h-3.5 w-3.5 motion-safe:animate-spin"
                />
              ) : (
                <QrCode aria-hidden="true" className="h-3.5 w-3.5" />
              )}
              {t(
                pending === "pair"
                  ? "settings.mobileControl.pairing"
                  : pairing
                    ? "settings.mobileControl.regenerate"
                    : "settings.mobileControl.pair",
              )}
            </Button>
          </div>
          {command.variables === "pair" && commandError}
          {running && pairing && pairing !== "expired" && (
            <PairingDetails pairing={pairing} onExpire={expire} />
          )}
        </SettingsCard>
      </SettingsBlock>
    </>
  );
}

function PairingDetails({
  pairing,
  onExpire,
}: {
  pairing: Pairing;
  onExpire: (pairing: Pairing) => void;
}) {
  const { t, i18n } = useTranslation();
  const tokenId = useId();
  const copying = useRef(false);
  const [copyState, setCopyState] = useState<
    "idle" | "pending" | "copied" | "failed"
  >("idle");
  const qr = useMemo(() => {
    try {
      const svg = renderSVG(pairing.token, { border: 4, pixelSize: 1 });
      return `data:image/svg+xml,${encodeURIComponent(svg)}`;
    } catch {
      return null;
    }
  }, [pairing.token]);

  useEffect(() => {
    const deadline = pairing.expiresAt;
    if (deadline === null) return;
    let timer: number;
    const checkExpiry = () => {
      window.clearTimeout(timer);
      const remaining = deadline - Date.now();
      if (remaining <= 0) onExpire(pairing);
      else
        timer = window.setTimeout(
          checkExpiry,
          Math.min(remaining, 2_147_483_647),
        );
    };
    checkExpiry();
    window.addEventListener("focus", checkExpiry);
    document.addEventListener("visibilitychange", checkExpiry);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("focus", checkExpiry);
      document.removeEventListener("visibilitychange", checkExpiry);
    };
  }, [pairing, onExpire]);

  async function copy() {
    if (copying.current) return;
    if (pairing.expiresAt !== null && pairing.expiresAt <= Date.now()) {
      onExpire(pairing);
      return;
    }
    copying.current = true;
    setCopyState("pending");
    try {
      await copyText(pairing.token);
      setCopyState("copied");
    } catch {
      setCopyState("failed");
    } finally {
      copying.current = false;
    }
  }
  return (
    <div className="flex flex-wrap items-start gap-5 p-4">
      {qr ? (
        <img
          src={qr}
          alt={t("settings.mobileControl.qrAlt")}
          width={240}
          height={240}
          draggable={false}
          className="h-auto w-60 max-w-full rounded-control border border-border bg-white [image-rendering:pixelated]"
        />
      ) : (
        <p role="alert" className="w-full text-caption text-danger-text">
          {t("settings.mobileControl.qrFailed")}
        </p>
      )}
      <div className="min-w-0 flex-[1_1_13rem] space-y-3">
        {pairing.code && (
          <div>
            <div className="text-caption text-fg-2">
              {t("settings.mobileControl.shortCode")}
            </div>
            <div
              translate="no"
              dir="ltr"
              className="select-text font-mono text-xl font-semibold tracking-wider text-fg-1"
            >
              {pairing.code}
            </div>
          </div>
        )}
        <div className="space-y-1.5">
          <label htmlFor={tokenId} className="text-body font-medium text-fg-1">
            {t("settings.mobileControl.token")}
          </label>
          <Textarea
            id={tokenId}
            readOnly
            value={pairing.token}
            translate="no"
            dir="ltr"
            rows={3}
            className="min-h-0 w-full resize-none break-all font-mono text-caption"
          />
          <Button
            variant="neutral"
            size="compact"
            disabled={copyState === "pending"}
            onClick={() => void copy()}
          >
            {copyState === "copied" ? (
              <Check aria-hidden="true" className="h-3.5 w-3.5" />
            ) : (
              <Copy aria-hidden="true" className="h-3.5 w-3.5" />
            )}
            <span aria-live="polite">
              {t(
                copyState === "copied"
                  ? "settings.mobileControl.copied"
                  : "settings.mobileControl.copy",
              )}
            </span>
          </Button>
          {copyState === "failed" && (
            <p role="alert" className="text-caption text-danger-text">
              {t("settings.mobileControl.copyFailed")}
            </p>
          )}
        </div>
        {pairing.expiresAt !== null && (
          <p className="text-caption text-fg-2">
            {t("settings.mobileControl.expires", {
              time: new Date(pairing.expiresAt).toLocaleString(i18n.language),
            })}
          </p>
        )}
      </div>
    </div>
  );
}
