import { useState } from "react";
import { ArrowRightLeft, ArrowUpRight, Laptop, LogOut, Moon, Sun } from "lucide-react";
import { setDensity, useInterfacePrefs } from "@/lib/interfacePrefs";
import { useCopy } from "@/lib/api/relayConsole";
import { toast } from "@/lib/toast";
import { useTheme } from "../theme-provider";
import type { ConnectionsProps } from "./Connections";

export default function Preferences({
  status,
  onLogin,
  onLogout,
  onAdvanced,
  switching,
}: ConnectionsProps & { switching: boolean }) {
  const copy = useCopy();
  const { theme, setTheme } = useTheme();
  const { density } = useInterfacePrefs();
  const [busy, setBusy] = useState(false);
  const account = status?.account;
  const syncedAt = status?.synchronizedAt && Date.parse(status.synchronizedAt);
  const lastSync =
    syncedAt && Number.isFinite(syncedAt)
      ? new Date(syncedAt).toLocaleString(undefined, {
          month: "short",
          day: "numeric",
          hour: "2-digit",
          minute: "2-digit",
        })
      : undefined;
  async function signOut() {
    setBusy(true);
    try {
      await onLogout();
    } catch {
      toast.error(
        copy("退出登录失败，请重试。", "Could not sign out. Try again."),
      );
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <section className="conn-panel">
        <div className="conn-setting">
          <div>
            <strong>
              {account?.email || copy("CloudRelay 账户", "CloudRelay account")}
            </strong>
            <small>
              {!account
                ? copy("登录后自动同步可用线路", "Sign in to sync your routes")
                : lastSync
                  ? copy("上次同步线路 ", "Routes last synced ") + lastSync
                  : copy("自动同步可用线路", "Routes sync automatically")}
            </small>
          </div>
          {account ? (
            <div className="flex shrink-0 flex-wrap items-center justify-end gap-2">
              {status.sessionRestorable && (
                <button
                  className="conn-open"
                  disabled={busy || switching || status.syncing}
                  onClick={onLogin}
                >
                  <ArrowRightLeft size={15} />
                  {copy("切换账号", "Switch account")}
                </button>
              )}
              <button
                className="conn-open"
                disabled={busy || switching}
                onClick={() => void signOut()}
              >
                <LogOut size={15} />
                {copy("退出登录", "Sign out")}
              </button>
            </div>
          ) : (
            <button className="conn-open" onClick={onLogin}>
              {copy("登录 / 注册", "Sign in / Register")}
            </button>
          )}
        </div>
      </section>
      <section className="conn-panel">
        <div className="conn-setting">
          <strong>{copy("外观", "Appearance")}</strong>
          <div className="conn-segment">
            {(
              [
                ["system", Laptop, copy("跟随系统", "System")],
                ["light", Sun, copy("浅色", "Light")],
                ["dark", Moon, copy("深色", "Dark")],
              ] as const
            ).map(([id, Icon, label]) => (
              <button
                key={id}
                onClick={() => setTheme(id)}
                aria-pressed={theme === id}
              >
                <Icon size={15} />
                {label}
              </button>
            ))}
          </div>
        </div>
        <div className="conn-setting">
          <strong>{copy("界面密度", "Density")}</strong>
          <div className="conn-segment">
            <button
              onClick={() => setDensity("compact")}
              aria-pressed={density === "compact"}
            >
              {copy("紧凑", "Compact")}
            </button>
            <button
              onClick={() => setDensity("comfortable")}
              aria-pressed={density === "comfortable"}
            >
              {copy("舒适", "Comfortable")}
            </button>
          </div>
        </div>
      </section>
      <button
        className="conn-link conn-mobile-advanced"
        disabled={switching}
        onClick={() => onAdvanced()}
      >
        {copy("高级模式", "Advanced mode")}
        <ArrowUpRight size={15} />
      </button>
      <button
        className="conn-link"
        disabled={switching}
        onClick={() => onAdvanced("settings")}
      >
        {copy("更多设置", "More settings")}
        <ArrowUpRight size={15} />
      </button>
    </>
  );
}
