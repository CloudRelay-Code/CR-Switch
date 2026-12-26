import { useEffect, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { invoke } from "@tauri-apps/api/core";
import { QRCodeSVG } from "qrcode.react";
import {
  ArrowLeft,
  ExternalLink,
  LoaderCircle,
  Monitor,
  Plus,
  ScanLine,
  Smartphone,
} from "lucide-react";
import { Switch } from "@/components/ui/switch";
import { settingsApi } from "@/lib/api/settings";
import { useCopy } from "@/lib/api/relayConsole";
import type { ConnectionsProps } from "./Connections";
import "./phoneControl.css";

const downloadsPage = "https://vpsairobot.com/downloads#software-cr-code";
type Device = { id: string; name: string; pairedAt: string };
type Status = {
  phase:
    | "disabled"
    | "starting"
    | "unavailable"
    | "online"
    | "consent"
    | "manual";
  computer: string;
  devices: Device[];
};
type Invitation = { token: string; expiresAt: string };
type Props = Pick<ConnectionsProps, "onLogin"> & {
  status?: ConnectionsProps["status"] & {
    consoleAuthorizationPending?: boolean;
  };
  onAuthorizeConsole?: (generation: number | null) => Promise<void>;
  accountPlaceholder?: ReactNode;
};

function PairingCode({
  code,
  refresh,
  busy,
}: {
  code: Invitation;
  refresh: () => void;
  busy: boolean;
}) {
  const c = useCopy();
  const [now, setNow] = useState(Date.now);
  const seconds = Math.ceil((Date.parse(code.expiresAt) - now) / 1000);
  const valid = seconds > 0;
  useEffect(() => {
    if (!valid) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [valid]);
  return (
    <div className="phone-code">
      {valid ? (
        <>
          <QRCodeSVG
            role="img"
            title={c("一次性配对码", "One-time pairing code")}
            value={code.token}
            size={244}
            marginSize={4}
          />
          <span role="timer">
            {c(`${seconds} 秒后失效`, `Expires in ${seconds}s`)}
          </span>
        </>
      ) : (
        <>
          <span role="status">{c("配对码已过期", "Pairing code expired")}</span>
          <button className="conn-open" disabled={busy} onClick={refresh}>
            {c("刷新配对码", "Refresh code")}
          </button>
        </>
      )}
    </div>
  );
}

function Devices({
  devices,
  busy,
  adding,
  toggle,
  forget,
}: {
  devices: Device[];
  busy: boolean;
  adding: boolean;
  toggle: () => void;
  forget: (id: string) => void;
}) {
  const c = useCopy();
  const [removing, setRemoving] = useState<string>();
  return (
    <div className="phone-devices">
      <div className="phone-row">
        <h2>{c("已配对的手机", "Paired phones")}</h2>
        <button
          className="conn-link"
          disabled={busy}
          onClick={() => {
            setRemoving(undefined);
            toggle();
          }}
        >
          {!adding && <Plus size={16} />}
          {adding ? c("收起", "Hide") : c("添加手机", "Add phone")}
        </button>
      </div>
      {devices.map((device) => (
        <div className="phone-row" key={device.id}>
          <span className="phone-name">
            <Smartphone size={18} />
            <bdi>{device.name}</bdi>
          </span>
          {removing === device.id ? (
            <div className="phone-actions">
              <button
                className="conn-link"
                disabled={busy}
                onClick={() => setRemoving(undefined)}
              >
                {c("取消", "Cancel")}
              </button>
              <button
                className="conn-open"
                disabled={busy}
                onClick={() => forget(device.id)}
              >
                {c("确认解除", "Confirm removal")}
              </button>
            </div>
          ) : (
            <button
              className="conn-link"
              disabled={busy}
              onClick={() => setRemoving(device.id)}
              aria-label={c(`解除配对 ${device.name}`, `Unpair ${device.name}`)}
            >
              {c("解除配对", "Unpair")}
            </button>
          )}
        </div>
      ))}
    </div>
  );
}

export default function PhoneControl({
  status,
  onLogin,
  onAuthorizeConsole,
  accountPlaceholder,
}: Props) {
  const c = useCopy();
  const client = useQueryClient();
  const account = status?.account;
  const sessionRevision = status?.sessionRevision;
  const usable =
    !!account &&
    status?.phase === "signedIn" &&
    sessionRevision !== undefined &&
    !accountPlaceholder;
  const apk = useQuery({
    queryKey: ["cr-code-android-download"],
    queryFn: () => invoke<string | null>("cr_code_download"),
    staleTime: 30 * 60 * 1000,
    refetchOnWindowFocus: false,
    retry: false,
  });
  const queryKey = ["phone-control", account?.id, sessionRevision] as const;
  const query = useQuery({
    queryKey,
    enabled: usable,
    queryFn: () => invoke<Status>("cr_code_status", { sessionRevision }),
    gcTime: 0,
    retry: false,
    refetchInterval: ({ state }) =>
      state.data?.phase === "disabled" ? false : 3000,
  });
  const data = usable ? query.data : undefined;
  const phase = data?.phase;
  const enabled = !!phase && phase !== "disabled";
  const ready =
    !query.isError &&
    (phase === "online" || phase === "consent" || phase === "manual");
  const devices = data?.devices ?? [];
  const [invitation, setInvitation] = useState<Invitation>();
  const [adding, setAdding] = useState(false);
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState("");
  const lock = useRef(false);
  const previousDevices = useRef<Device[] | undefined>(undefined);

  useEffect(() => {
    const previous = previousDevices.current;
    const paired = data?.devices.some(
      (device) =>
        previous &&
        !previous.some(
          (d) => d.id === device.id && d.pairedAt === device.pairedAt,
        ),
    );
    if (data) previousDevices.current = data.devices;
    if (!ready || paired) {
      setInvitation(undefined);
      setAdding(false);
    }
    if (paired) setFailure("");
  }, [data, ready]);

  async function run(action: string, task: () => Promise<void>) {
    if (lock.current) return;
    lock.current = true;
    setFailure("");
    setBusy(action);
    try {
      await task();
    } catch {
      setFailure(
        c("操作未完成，请重试。", "Could not complete this action. Try again."),
      );
    } finally {
      lock.current = false;
      setBusy("");
    }
  }

  function update(enabled: boolean) {
    void run("toggle", async () => {
      setInvitation(undefined);
      await client.cancelQueries({ queryKey });
      const next = await invoke<Status>("cr_code_set_enabled", {
        sessionRevision,
        enabled,
      });
      await client.cancelQueries({ queryKey });
      client.setQueryData(queryKey, next);
    });
  }

  function invite() {
    void run("invite", async () => {
      const result = await invoke<Invitation>("cr_code_invite", {
        sessionRevision,
      });
      setInvitation(result);
    });
  }

  function forget(deviceId: string) {
    void run("forget", async () => {
      await invoke("cr_code_revoke", { sessionRevision, deviceId });
      await query.refetch();
    });
  }

  const waiting = !!busy;
  const code = ready && invitation;
  const pending = status?.consoleAuthorizationPending;
  const hints = {
    starting: c("正在准备连接…", "Getting ready…"),
    unavailable: c(
      "连接服务暂不可用，将自动重试。",
      "Connection unavailable. Retrying automatically.",
    ),
    consent: c(
      "授权后可自动连接，也可以扫码配对。",
      "Authorize automatic connections or pair by QR code.",
    ),
    manual: c(
      "暂时无法自动连接，请扫码配对。",
      "Automatic connection unavailable. Pair by QR code.",
    ),
    online: c("已允许同账号的手机连接", "Phones on your account can connect"),
    disabled: c(
      "开启后，同账号的手机可查看和操作本机编程会话。",
      "Allow phones on your account to view and control coding sessions on this computer.",
    ),
  };
  const hint = !usable
    ? c(
        "登录后，用同一账号连接手机。",
        "Sign in to connect a phone on the same account.",
      )
    : query.isError
      ? c("无法读取连接状态", "Could not check connection")
      : phase
        ? hints[phase]
        : c("正在检查连接…", "Checking connection…");
  return (
    <section className="conn-panel phone-control">
      <div className="conn-setting">
        <div className="phone-host">
          <Monitor size={21} aria-hidden="true" />
          <div>
            <strong>{data?.computer || c("这台电脑", "This computer")}</strong>
            {!accountPlaceholder && <small role="status">{hint}</small>}
          </div>
        </div>
        {accountPlaceholder ||
          (!usable ? (
            <button className="conn-primary brand-action" onClick={onLogin}>
              {c("登录", "Sign in")}
            </button>
          ) : (
            data && (
              <Switch
                checked={enabled}
                aria-label={c("允许手机控制", "Allow phone control")}
                disabled={waiting}
                onCheckedChange={update}
              />
            )
          ))}
      </div>
      {usable && (query.isError || phase === "unavailable") && (
        <button
          className="conn-link phone-retry"
          disabled={waiting || query.isFetching}
          onClick={() => (query.isError ? void query.refetch() : update(true))}
        >
          {c("重试", "Retry")}
        </button>
      )}
      {failure && (
        <p className="phone-error" role="alert">
          {failure}
        </p>
      )}
      {ready && devices.length > 0 && (
        <Devices
          devices={devices}
          busy={waiting}
          adding={adding}
          forget={forget}
          toggle={() => {
            setAdding(!adding);
            setInvitation(undefined);
          }}
        />
      )}
      {(!devices.length || adding) && (
        <div className="phone-setup">
          {code ? (
            <PairingCode
              key={code.expiresAt}
              code={code}
              refresh={invite}
              busy={waiting}
            />
          ) : (
            <div className="phone-code">
              {apk.isPending ? (
                <div
                  className="grid size-[180px] place-items-center"
                  role="status"
                >
                  <LoaderCircle
                    size={20}
                    className="motion-safe:animate-spin"
                  />
                </div>
              ) : (
                <QRCodeSVG
                  role="img"
                  title={c("CR-Code 下载二维码", "CR-Code download QR code")}
                  value={apk.data || downloadsPage}
                  size={180}
                  marginSize={4}
                  level="M"
                />
              )}
              <button
                className="conn-link"
                disabled={waiting}
                onClick={() =>
                  void run("download", () =>
                    settingsApi.openExternal(downloadsPage),
                  )
                }
              >
                {c("打开下载页", "Open downloads")}
                <ExternalLink size={14} />
              </button>
            </div>
          )}
          <div className="phone-instructions">
            {code ? (
              <>
                <h2>{c("用 CR-Code 扫码配对", "Scan with CR-Code")}</h2>
                <p>
                  {c(
                    "在 CR-Code 中选择「扫描二维码」。配对后，手机可操作本机编程会话，请勿分享此码。",
                    "Choose “Scan QR code” in CR-Code. This grants control of local coding sessions. Keep this code private.",
                  )}
                </p>
                <button
                  className="conn-link"
                  disabled={waiting}
                  onClick={() => setInvitation(undefined)}
                >
                  <ArrowLeft size={16} />
                  {c("返回下载码", "Back to download")}
                </button>
              </>
            ) : (
              <>
                <h2>{c("扫码下载 CR-Code", "Scan to get CR-Code")}</h2>
                <p>
                  {apk.isPending || apk.data
                    ? c(
                        "用 Android 手机相机扫码安装。",
                        "Scan with your Android camera to install.",
                      )
                    : c(
                        "用手机相机扫码，在 CR-Code 下选择 Android 下载。",
                        "Scan with your camera and download Android under CR-Code.",
                      )}
                </p>
                {phase === "manual" || phase === "consent" ? (
                  <p>
                    {c(
                      "安装后，打开 CR-Code 扫描配对码。",
                      "Then scan the pairing code in CR-Code.",
                    )}
                  </p>
                ) : (
                  <p>
                    {enabled
                      ? c(
                          "在 App 登录同一账号即可自动连接。没有登录入口时，选择扫码配对。",
                          "Sign in to the same account to connect automatically. If the app has no sign-in, pair by QR code.",
                        )
                      : c(
                          "开启手机控制后，在 App 登录同一账号。",
                          "Turn on phone control and sign in to the app with the same account.",
                        )}
                  </p>
                )}
                {account && (
                  <span className="phone-account">{account.email}</span>
                )}
                {phase === "consent" && !onAuthorizeConsole && (
                  <button
                    className="conn-open"
                    disabled={waiting}
                    onClick={onLogin}
                  >
                    {c("重新登录以授权", "Sign in again to authorize")}
                  </button>
                )}
                {phase === "consent" &&
                  onAuthorizeConsole &&
                  status?.browserConsoleAvailable && (
                    <button
                      className="conn-primary brand-action"
                      disabled={waiting}
                      onClick={() =>
                        void run("authorize", () =>
                          onAuthorizeConsole(
                            pending ? null : status.generation,
                          ),
                        )
                      }
                    >
                      {pending
                        ? c("取消授权", "Cancel")
                        : c("授权自动连接", "Authorize connection")}
                    </button>
                  )}
                {ready && (
                  <button
                    className={phase === "manual" ? "conn-open" : "conn-link"}
                    disabled={waiting}
                    onClick={invite}
                  >
                    {busy === "invite" ? (
                      <LoaderCircle
                        className="motion-safe:animate-spin"
                        size={16}
                      />
                    ) : (
                      <ScanLine size={17} />
                    )}
                    {c("扫码配对", "Pair by QR code")}
                  </button>
                )}
              </>
            )}
          </div>
        </div>
      )}
    </section>
  );
}
