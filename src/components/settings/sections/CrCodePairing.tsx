import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Switch } from "@/components/ui/switch";

type Status = {
  enabled: boolean;
  phase:
    | "signedOut"
    | "connecting"
    | "online"
    | "consent"
    | "missing"
    | "unavailable"
    | "disabled";
};

export function CrCodePairing() {
  const { t } = useTranslation();
  const label = (name: string) => t("settings.mobileControl.crCode." + name);
  const [status, setStatus] = useState<Status>();
  const [failed, setFailed] = useState(false);
  const [saving, setSaving] = useState(false);
  const sequence = useRef(0);
  useEffect(() => {
    if (saving) return;
    async function refresh() {
      const id = ++sequence.current;
      try {
        const next = await invoke<Status>("cr_code_status");
        if (sequence.current === id) setStatus(next);
      } catch {
        if (sequence.current === id) setStatus(undefined);
      }
    }
    void refresh();
    const timer = setInterval(refresh, 4000);
    return () => {
      ++sequence.current;
      clearInterval(timer);
    };
  }, [saving]);

  async function toggle(enabled: boolean) {
    if (saving) return;
    ++sequence.current;
    setSaving(true);
    setFailed(false);
    try {
      setStatus(await invoke<Status>("cr_code_set_enabled", { enabled }));
    } catch {
      setFailed(true);
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="flex items-center gap-4 rounded-lg border px-4 py-3">
      <div className="flex-1">
        <label htmlFor="cr-code-pairing" className="text-sm font-medium">
          {label("title")}
        </label>
        <p
          id="cr-code-detail"
          aria-live="polite"
          className="mt-1 text-xs text-muted-foreground"
        >
          {label(status?.phase ?? "unavailable")}
        </p>
        {failed && (
          <p role="alert" className="text-xs text-destructive">
            {label("failed")}
          </p>
        )}
      </div>
      <Switch
        id="cr-code-pairing"
        aria-describedby="cr-code-detail"
        checked={status?.enabled === true}
        disabled={!status || saving}
        onCheckedChange={toggle}
      />
    </section>
  );
}
