import { useEffect, useState } from "react";
import type { Provider } from "@/types";
import { Button } from "@/components/ui/button";
import { Input, fieldClass } from "@/components/ui/input";
import { cursorGatewayApi, type CursorGateway } from "@/lib/api/cursorGateway";
import {
  gatewayProblem,
  useCursorGatewayText,
  type CursorGatewayText,
} from "@/i18n/cursorGateway";
import { CursorGatewayEditor } from "./CursorGatewayEditor";
import { CursorBackupKeys } from "./CursorBackupKeys";

function ConnectGateway({
  text,
  connected,
}: {
  text: CursorGatewayText;
  connected: (g: CursorGateway) => void;
}) {
  const [open, setOpen] = useState(false),
    [address, setAddress] = useState(""),
    [name, setName] = useState("");
  const [admin, setAdmin] = useState(""),
    [saveChat, setSaveChat] = useState(false),
    [chat, setChat] = useState("");
  const [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  function clearTokens() {
    setAdmin("");
    setChat("");
  }
  async function connect() {
    if (busy) return;
    const managementToken = admin,
      chatToken = saveChat ? chat : null;
    setBusy(true);
    setError("");
    clearTokens();
    try {
      const gateway = await cursorGatewayApi.connect(
        address.trim(),
        name.trim(),
        managementToken,
        chatToken,
      );
      connected(gateway);
      setOpen(false);
      setAddress("");
      setName("");
      setSaveChat(false);
    } catch (e) {
      setError(gatewayProblem(e, text));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div>
      <Button
        variant="outline"
        aria-expanded={open}
        disabled={busy}
        onClick={() => {
          clearTokens();
          setSaveChat(false);
          setError("");
          setOpen(!open);
        }}
      >
        {text.connectGateway}
      </Button>
      {open && (
        <form
          className="mt-3 space-y-3 rounded-panel border border-border p-3"
          onSubmit={(e) => {
            e.preventDefault();
            void connect();
          }}
        >
          <fieldset disabled={busy} className="grid gap-3 sm:grid-cols-2">
            <label className="grid gap-1">
              {text.address}
              <Input
                type="url"
                value={address}
                onChange={(e) => {
                  setAddress(e.target.value);
                  clearTokens();
                  setError("");
                }}
                placeholder="https://gateway.example.com"
                required
              />
            </label>
            <label className="grid gap-1">
              {text.name}
              <Input
                value={name}
                onChange={(e) => setName(e.target.value)}
                maxLength={120}
              />
            </label>
            <label className="grid gap-1">
              {text.admin}
              <Input
                type="password"
                autoComplete="new-password"
                value={admin}
                onChange={(e) => setAdmin(e.target.value)}
                required
              />
            </label>
            <label className="flex items-center gap-2 self-end pb-2">
              <input
                type="checkbox"
                checked={saveChat}
                onChange={(e) => {
                  setSaveChat(e.target.checked);
                  setChat("");
                }}
              />
              {text.saveChat}
            </label>
            {saveChat && (
              <label className="grid gap-1">
                {text.chat}
                <Input
                  type="password"
                  autoComplete="new-password"
                  value={chat}
                  onChange={(e) => setChat(e.target.value)}
                  required
                />
              </label>
            )}
          </fieldset>
          {error && (
            <p role="alert" className="text-danger">
              {error}
            </p>
          )}
          <Button
            type="submit"
            disabled={
              busy ||
              !address.trim() ||
              !admin.trim() ||
              (saveChat && (!chat.trim() || chat.trim() === admin.trim()))
            }
          >
            {text.connect}
          </Button>
        </form>
      )}
    </div>
  );
}

export function CursorGatewayPanel({
  providers,
}: {
  providers: Record<string, Provider>;
}) {
  const text = useCursorGatewayText();
  const [gateways, setGateways] = useState<CursorGateway[]>([]),
    [target, setTarget] = useState("");
  const [error, setError] = useState(""),
    [notice, setNotice] = useState(""),
    [forget, setForget] = useState(false);
  const [version, setVersion] = useState(0),
    [reload, setReload] = useState(0),
    [busy, setBusy] = useState(false);
  const gateway = gateways.find((g) => g.id === target);
  useEffect(() => {
    let active = true;
    cursorGatewayApi
      .list()
      .then((v) => {
        if (active) setGateways(v);
      })
      .catch((e) => {
        if (active) setError(gatewayProblem(e, text));
      });
    return () => {
      active = false;
    };
  }, [text, reload]);
  useEffect(() => {
    const invalidate = () => setVersion((v) => v + 1);
    window.addEventListener("cursor-profile-drafts-changed", invalidate);
    window.addEventListener("cursor-model-tools-changed", invalidate);
    return () => {
      window.removeEventListener("cursor-profile-drafts-changed", invalidate);
      window.removeEventListener("cursor-model-tools-changed", invalidate);
    };
  }, []);
  function select(id: string) {
    setTarget(id);
    setError("");
    setNotice("");
    setForget(false);
  }
  function connected(g: CursorGateway) {
    setGateways((prev) => [...prev.filter((item) => item.id !== g.id), g]);
    select(g.id);
    setVersion((v) => v + 1);
    window.dispatchEvent(new Event("cursor-gateways-changed"));
  }
  async function action(remove: boolean) {
    if (!gateway || busy) return;
    setBusy(true);
    setError("");
    setNotice("");
    try {
      if (remove) {
        await cursorGatewayApi.disconnect(gateway.id);
        setGateways((prev) => prev.filter((g) => g.id !== gateway.id));
        select("");
        window.dispatchEvent(new Event("cursor-gateways-changed"));
      } else {
        await cursorGatewayApi.copyChat(gateway.id);
        setNotice(text.copied);
      }
    } catch (e) {
      setError(gatewayProblem(e, text));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section
      aria-label={text.title}
      className="space-y-4 rounded-panel border border-border bg-surface p-4 text-body"
    >
      <h3 className="font-semibold text-fg-1">{text.title}</h3>
      <ConnectGateway key={target} text={text} connected={connected} />
      <label className="grid max-w-md gap-1">
        {text.target}
        <select
          className={fieldClass + " h-control"}
          disabled={busy}
          value={gateway?.id ?? ""}
          onChange={(e) => select(e.target.value)}
        >
          <option value="">{text.choose}</option>
          {gateways.map((g) => (
            <option key={g.id} value={g.id}>
              {g.name}
            </option>
          ))}
        </select>
      </label>
      {error && (
        <div className="flex items-center gap-2">
          <p className="text-danger" role="alert">
            {error}
          </p>
          <Button
            variant="quiet"
            onClick={() => {
              setError("");
              setReload((v) => v + 1);
            }}
          >
            {text.refresh}
          </Button>
        </div>
      )}
      {gateway && (
        <>
          <div className="flex flex-wrap items-center gap-2">
            <code className="grow break-all text-fg-2">
              {gateway.address}/v1
            </code>
            {gateway.hasChatToken && (
              <Button
                size="sm"
                variant="outline"
                disabled={busy}
                onClick={() => action(false)}
              >
                {text.copyChat}
              </Button>
            )}
            {forget ? (
              <>
                <Button
                  size="sm"
                  variant="destructive"
                  disabled={busy}
                  onClick={() => action(true)}
                >
                  {text.forgetConfirm}
                </Button>
                <Button
                  size="sm"
                  variant="quiet"
                  disabled={busy}
                  onClick={() => setForget(false)}
                >
                  {text.cancel}
                </Button>
              </>
            ) : (
              <Button
                size="sm"
                variant="quiet"
                disabled={busy}
                onClick={() => setForget(true)}
              >
                {text.disconnect}
              </Button>
            )}
          </div>
          {notice && <p role="status">{notice}</p>}
          <CursorGatewayEditor
            key={gateway.id + "-" + version}
            gateway={gateway}
            providers={providers}
            text={text}
          />
        </>
      )}
      <CursorBackupKeys
        providers={providers}
        text={text}
        onChange={() => setVersion((v) => v + 1)}
      />
    </section>
  );
}
