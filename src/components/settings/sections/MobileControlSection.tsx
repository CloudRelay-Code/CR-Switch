import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  connectMobilePage,
  weixinAdvanced,
  type WeixinAdvanced,
} from "@/lib/api/mobileControl";

const fields = {
  weixinConnectAccountId: "account",
  weixinConnectBaseUrl: "baseUrl",
  weixinConnectRouteTag: "routeTag",
  weixinConnectCodexPath: "cli",
} as const;

export function MobileControlSection() {
  const { t } = useTranslation();
  const label = (key: string) => t("settings.mobileControl." + key);
  const [opened, setOpened] = useState(
    () => sessionStorage.getItem("crs-weixin-advanced") === "1",
  );
  const [saved, setSaved] = useState<WeixinAdvanced>();
  const [draft, setDraft] = useState<WeixinAdvanced>();
  const [token, setToken] = useState("");
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const [reload, setReload] = useState(0);
  const lock = useRef(false);
  const frame = useRef<HTMLIFrameElement>(null);

  useEffect(() => {
    const advanced = () => {
      sessionStorage.removeItem("crs-weixin-advanced");
      setOpened(true);
    };
    window.addEventListener("crs-open-weixin-form", advanced);
    sessionStorage.removeItem("crs-weixin-advanced");
    return () => window.removeEventListener("crs-open-weixin-form", advanced);
  }, []);
  useEffect(() => {
    if (!opened) return;
    let active = true;
    setError("");
    weixinAdvanced()
      .then((value) => {
        if (active) {
          setSaved(value);
          setDraft(value);
        }
      })
      .catch(() => {
        if (active) setError(t("settings.mobileControl.loadFailed"));
      });
    return () => {
      active = false;
    };
  }, [opened, reload, t]);

  const changed =
    saved && draft
      ? Object.fromEntries(
          (Object.keys(fields) as (keyof typeof fields)[])
            .filter((key) => saved[key] !== draft[key])
            .map((key) => [key, draft[key]]),
        )
      : {};
  if (token) changed.weixinConnectToken = token;
  const canSave = Object.keys(changed).length > 0;

  async function save() {
    if (!canSave || lock.current) return;
    lock.current = true;
    setSaving(true);
    setError("");
    try {
      const result = await weixinAdvanced(changed);
      setSaved(result);
      setDraft(result);
      setToken("");
    } catch {
      setError(label("saveFailed"));
    } finally {
      lock.current = false;
      setSaving(false);
    }
  }

  function changeOpen(open: boolean) {
    if (!open) {
      if (lock.current) return;
      setDraft(undefined);
      setSaved(undefined);
      setToken("");
      setError("");
    }
    setOpened(open);
  }

  return (
    <>
      <iframe
        ref={frame}
        title={label("panelTitle")}
        src="./codex-mobile.html"
        onLoad={(event) => connectMobilePage(event.currentTarget)}
        className="block min-h-0 w-full flex-1 border-0"
      />
      <Dialog open={opened} onOpenChange={changeOpen}>
        <DialogContent
          aria-describedby={undefined}
          className="w-[calc(100%-2rem)] motion-reduce:animate-none"
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            frame.current?.focus();
          }}
        >
          <DialogHeader>
            <DialogTitle>{label("advanced")}</DialogTitle>
          </DialogHeader>
          <form
            className="flex min-h-0 flex-auto flex-col"
            onSubmit={(event) => {
              event.preventDefault();
              void save();
            }}
          >
            <div className="min-h-0 space-y-3 overflow-y-auto px-6 py-1">
              {draft ? (
                <>
                  {(
                    Object.entries(fields) as [keyof typeof fields, string][]
                  ).map(([name, key]) => (
                    <label
                      key={name}
                      className="grid gap-1 text-body font-medium text-fg-1"
                    >
                      {label(key)}
                      <Input
                        value={draft[name]}
                        disabled={saving}
                        onChange={(event) =>
                          setDraft({ ...draft, [name]: event.target.value })
                        }
                      />
                    </label>
                  ))}
                  <label className="grid gap-1 text-body font-medium text-fg-1">
                    {label("token")}
                    <Input
                      type="password"
                      autoComplete="new-password"
                      value={token}
                      disabled={saving}
                      placeholder={draft.hasToken ? "••••••••" : ""}
                      onChange={(event) => setToken(event.target.value)}
                    />
                  </label>
                </>
              ) : !error ? (
                <p role="status" className="text-body text-fg-2">
                  {t("common.loading")}
                </p>
              ) : null}
              {error && (
                <div className="flex flex-wrap items-center gap-2">
                  <p role="alert" className="text-body text-danger-text">
                    {error}
                  </p>
                  {!draft && (
                    <Button
                      type="button"
                      variant="neutral"
                      size="compact"
                      onClick={() => setReload((current) => current + 1)}
                    >
                      {label("retry")}
                    </Button>
                  )}
                </div>
              )}
            </div>
            <DialogFooter>
              <DialogClose asChild>
                <Button type="button" variant="neutral" disabled={saving}>
                  {t("common.close")}
                </Button>
              </DialogClose>
              <Button type="submit" disabled={!canSave || saving}>
                {label("save")}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </>
  );
}
