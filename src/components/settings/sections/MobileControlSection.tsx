import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { CrCodePairing } from "./CrCodePairing";
import { Button } from "@/components/ui/button";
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
  const form = useRef<HTMLFormElement>(null);

  useEffect(() => {
    const advanced = () => {
      setOpened(true);
      form.current?.scrollIntoView?.({ block: "start" });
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
        if (active) setError(label("loadFailed"));
      });
    return () => {
      active = false;
    };
  }, [opened, reload, t]);

  async function save() {
    if (!saved || !draft || lock.current) return;
    lock.current = true;
    setSaving(true);
    setError("");
    try {
      const changed = Object.fromEntries(
        (Object.keys(fields) as (keyof typeof fields)[])
          .filter((key) => saved[key] !== draft[key])
          .map((key) => [key, draft[key]]),
      );
      if (token) changed.weixinConnectToken = token;
      if (Object.keys(changed).length) {
        const result = await weixinAdvanced(changed);
        setSaved(result);
        setDraft(result);
        setToken("");
      }
    } catch {
      setError(label("saveFailed"));
    } finally {
      lock.current = false;
      setSaving(false);
    }
  }

  return (
    <div className="space-y-4">
      <CrCodePairing />
      <iframe
        title={label("panelTitle")}
        src="./codex-mobile.html"
        onLoad={(event) => connectMobilePage(event.currentTarget)}
        className="w-full min-h-[29rem] rounded-lg border"
      />
      <Button
        variant="outline"
        type="button"
        aria-expanded={opened}
        onClick={() => {
          setToken("");
          setOpened(!opened);
          setDraft(undefined);
          setSaved(undefined);
          setError("");
        }}
      >
        {label("advanced")}
      </Button>
      {opened && (
        <form
          ref={form}
          className="grid max-w-2xl gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          {draft && (
            <>
              {(Object.entries(fields) as [keyof typeof fields, string][]).map(
                ([name, key]) => (
                  <label key={name} className="grid gap-1 text-sm">
                    {label(key)}
                    <Input
                      value={draft[name]}
                      onChange={(event) =>
                        setDraft({ ...draft, [name]: event.target.value })
                      }
                    />
                  </label>
                ),
              )}
              <label className="grid gap-1 text-sm">
                {label("token")}
                <Input
                  type="password"
                  autoComplete="new-password"
                  value={token}
                  placeholder={draft.hasToken ? "••••••••" : ""}
                  onChange={(event) => setToken(event.target.value)}
                />
              </label>
              <Button
                type="submit"
                className="justify-self-start"
                disabled={saving}
              >
                {label("save")}
              </Button>
            </>
          )}
          {error && (
            <div role="alert">
              {error}{" "}
              {!draft && (
                <Button
                  type="button"
                  variant="ghost"
                  onClick={() => setReload(reload + 1)}
                >
                  {label("retry")}
                </Button>
              )}
            </div>
          )}
        </form>
      )}
    </div>
  );
}
