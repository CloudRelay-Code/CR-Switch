import { useEffect, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Globe, Loader2, LogOut, UserRound } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { CloudRelayStatus } from "@/lib/api/cloudrelay";
import { cloudRelayErrorKey } from "@/lib/api/cloudrelay";
import { useCopy } from "@/lib/api/relayConsole";
import { authorContactHint } from "@/lib/crSwitch";
import { Register } from "./console/Register";

export function QuickSignIn({
  status,
  onSelect,
  onMore,
}: {
  status: CloudRelayStatus;
  onSelect: (generation: number, id: string) => Promise<unknown>;
  onMore: () => void;
}) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string>();
  const account = status.rememberedAccounts?.[0];
  if (!account || status.phase !== "signedOut") return null;
  return (
    <div className="flex max-w-full flex-wrap items-center gap-2">
      <Button
        type="button"
        className="min-w-0 max-w-full"
        title={account.email}
        disabled={busy || status.syncing}
        onClick={async () => {
          setBusy(true);
          setFailure(undefined);
          try {
            await onSelect(status.generation, account.id);
          } catch (error) {
            setFailure(cloudRelayErrorKey(error));
          } finally {
            setBusy(false);
          }
        }}
      >
        {busy ? (
          <Loader2
            aria-hidden="true"
            className="size-4 shrink-0 motion-safe:animate-spin"
          />
        ) : (
          <UserRound aria-hidden="true" className="size-4 shrink-0" />
        )}
        <span className="truncate">{account.email}</span>
        <span className="shrink-0">
          {t("cloudrelay.quickSignIn", "一键登录")}
        </span>
      </Button>
      <Button type="button" variant="link" disabled={busy} onClick={onMore}>
        {t("cloudrelay.otherAccounts", "其他账号")}
      </Button>
      {failure && (
        <p role="alert" className="w-full text-sm text-danger-text">
          {t(failure)}
        </p>
      )}
    </div>
  );
}

interface CloudRelayLoginDialogProps {
  connections?: boolean;
  open: boolean;
  status: CloudRelayStatus | undefined;
  onClose: () => void;
  onPassword: (email: string, password: string) => Promise<unknown>;
  onTotp: (code: string) => Promise<unknown>;
  onBrowser: () => Promise<unknown>;
  onCancel: () => Promise<unknown>;
  onSwitchAccount?: (generation: number, id: string | null) => Promise<unknown>;
  onForgetAccount?: (generation: number, id: string) => Promise<unknown>;
}

export function CloudRelayLoginDialog({
  open,
  onClose,
  ...actions
}: CloudRelayLoginDialogProps) {
  return (
    <Dialog
      open={open}
      onOpenChange={(visible) => {
        if (!visible) onClose();
      }}
    >
      {open && <LoginForm onClose={onClose} {...actions} />}
    </Dialog>
  );
}

function LoginForm({
  connections,
  status,
  onClose,
  onPassword,
  onTotp,
  onBrowser,
  onCancel,
  onSwitchAccount,
  onForgetAccount,
}: Omit<CloudRelayLoginDialogProps, "open">) {
  const { t } = useTranslation();
  const copy = useCopy();
  const [registering, setRegistering] = useState(false);
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [totp, setTotp] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string>();
  const [forgetId, setForgetId] = useState<string>();
  const [selectedId, setSelectedId] = useState<string>();
  const [showPassword, setShowPassword] = useState(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const needsTotp = status?.phase === "totpRequired";
  const browserPending = status?.phase === "browserPending";
  const checking = !status || status.phase === "checking";
  const passwordAvailable = status?.passwordAvailable === true;
  const canRegister = status?.phase === "signedOut" && !status.account;
  const currentError = error ?? status?.error;
  const saved = status?.rememberedAccounts ?? [];
  const switching = Boolean(status?.account);
  const showAccounts =
    !checking &&
    !browserPending &&
    !needsTotp &&
    saved.length > 0 &&
    !!onSwitchAccount;
  const browserAvailable =
    status?.browserAvailable || status?.capabilitiesKnown === false;
  const compact = (switching || saved.length > 0) && browserAvailable;

  const run = async (action: () => Promise<unknown>) => {
    if (pending) return;
    setPending(true);
    setForgetId(undefined);
    setError(undefined);
    try {
      await action();
    } catch (failure) {
      setError(typeof failure === "string" ? failure : "generic");
    } finally {
      setSelectedId(undefined);
      setPending(false);
    }
  };

  const startLogin = async (action: () => Promise<unknown>) => {
    if (status?.account) {
      if (!onSwitchAccount || !status.sessionRestorable) return;
      await onSwitchAccount(status.generation, null);
      if (!mounted.current) return;
    }
    await action();
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (needsTotp) {
      if (!/^\d{6}$/.test(totp)) return;
      void run(() => onTotp(totp));
      setTotp("");
    } else if (email.trim() && password && passwordAvailable) {
      void run(() => startLogin(() => onPassword(email.trim(), password)));
      setPassword("");
    }
  };

  if (registering && canRegister) {
    return (
      <Register
        initialEmail={email}
        passwordAvailable={passwordAvailable}
        onBack={(address) => {
          setEmail(address);
          setRegistering(false);
        }}
      />
    );
  }

  const fields = (
    <div className="min-h-0 space-y-3 overflow-y-auto px-6 pb-4 pt-2">
      {currentError && (
        <div role="alert" className="space-y-1 text-sm">
          <p className="text-danger-text">
            {t(cloudRelayErrorKey(currentError))}
          </p>
          <p className="text-fg-2">{authorContactHint(t)}</p>
        </div>
      )}
      {showAccounts && (
        <ul className="space-y-2">
          {saved.map(({ id, email }) => (
            <li key={id} className="flex items-center gap-1.5">
              <Button
                type="button"
                variant="outline"
                className="min-w-0 flex-1 justify-start"
                title={email}
                disabled={pending || status.syncing}
                onClick={() => {
                  setSelectedId(id);
                  void run(() => onSwitchAccount(status.generation, id));
                }}
              >
                {selectedId === id ? (
                  <Loader2
                    aria-hidden="true"
                    className="size-4 shrink-0 motion-safe:animate-spin"
                  />
                ) : (
                  <UserRound aria-hidden="true" className="size-4 shrink-0" />
                )}
                <span className="truncate">{email}</span>
                <span className="ms-auto shrink-0 text-action-text">
                  {t("cloudrelay.quickSignIn", "一键登录")}
                </span>
              </Button>
              {onForgetAccount &&
                (forgetId === id ? (
                  <>
                    <Button
                      type="button"
                      size="sm"
                      variant="destructive"
                      onClick={() =>
                        void run(() => onForgetAccount(status.generation, id))
                      }
                    >
                      {t("cloudrelay.confirmSignOut", "确认退出")}
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      onClick={() => setForgetId(undefined)}
                    >
                      {t("common.cancel")}
                    </Button>
                  </>
                ) : (
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    title={t("cloudrelay.logout")}
                    aria-label={t("cloudrelay.signOutSaved", {
                      email,
                      defaultValue: "退出 {{email}}",
                    })}
                    disabled={pending || status.syncing}
                    onClick={() => setForgetId(id)}
                  >
                    <LogOut aria-hidden="true" className="size-4" />
                  </Button>
                ))}
            </li>
          ))}
        </ul>
      )}
      {(checking || browserPending) && (
        <p role="status" className="flex items-center gap-2 text-sm text-fg-2">
          <Loader2
            aria-hidden="true"
            className="size-4 motion-safe:animate-spin"
          />
          {t(
            browserPending
              ? "cloudrelay.browserPending"
              : "cloudrelay.checking",
          )}
        </p>
      )}
      {browserPending ? (
        <Button
          variant="outline"
          type="button"
          disabled={pending}
          onClick={() => void run(onCancel)}
        >
          {t("cloudrelay.cancelSignIn")}
        </Button>
      ) : (
        !checking && (
          <>
            {!needsTotp && browserAvailable && (
              <Button
                className="w-full"
                variant={showAccounts ? "outline" : "default"}
                type="button"
                disabled={pending || status.syncing}
                onClick={() => void run(() => startLogin(onBrowser))}
              >
                <Globe aria-hidden="true" className="size-4" />
                {switching || showAccounts
                  ? t("cloudrelay.signInBrowserOther", "用浏览器登录其他账号")
                  : t("cloudrelay.signInBrowser")}
              </Button>
            )}
            {!needsTotp && compact && passwordAvailable && !showPassword && (
              <Button
                type="button"
                className="w-full"
                variant="link"
                disabled={pending}
                onClick={() => setShowPassword(true)}
              >
                {t("cloudrelay.signInPassword")}
              </Button>
            )}
            {(needsTotp ||
              (passwordAvailable && (!compact || showPassword))) && (
              <form className="space-y-3" onSubmit={submit}>
                {needsTotp ? (
                  <div className="space-y-1.5">
                    <label
                      htmlFor="cloudrelay-totp"
                      className="text-sm font-medium"
                    >
                      {t("cloudrelay.totpCode")}
                    </label>
                    <Input
                      id="cloudrelay-totp"
                      inputMode="numeric"
                      autoComplete="one-time-code"
                      maxLength={6}
                      value={totp}
                      onChange={(event) =>
                        setTotp(
                          event.target.value.replace(/\D/g, "").slice(0, 6),
                        )
                      }
                    />
                  </div>
                ) : (
                  <>
                    <div className="space-y-1.5">
                      <label
                        htmlFor="cloudrelay-email"
                        className="text-sm font-medium"
                      >
                        {t("cloudrelay.email")}
                      </label>
                      <Input
                        id="cloudrelay-email"
                        type="email"
                        autoComplete="username"
                        required
                        value={email}
                        onChange={(event) => setEmail(event.target.value)}
                      />
                    </div>
                    <div className="space-y-1.5">
                      <label
                        htmlFor="cloudrelay-password"
                        className="text-sm font-medium"
                      >
                        {t("cloudrelay.password")}
                      </label>
                      <Input
                        id="cloudrelay-password"
                        type="password"
                        autoComplete="current-password"
                        required
                        value={password}
                        onChange={(event) => setPassword(event.target.value)}
                      />
                    </div>
                  </>
                )}
                <Button
                  className="w-full"
                  variant={
                    needsTotp || !browserAvailable ? "default" : "outline"
                  }
                  type="submit"
                  disabled={
                    pending ||
                    (needsTotp ? totp.length !== 6 : !email.trim() || !password)
                  }
                >
                  {t(
                    needsTotp
                      ? "cloudrelay.verifyTotp"
                      : "cloudrelay.signInPassword",
                  )}
                </Button>
              </form>
            )}
            {needsTotp ? (
              <Button
                className="w-full"
                variant="outline"
                type="button"
                disabled={pending}
                onClick={() => void run(onCancel)}
              >
                {t("cloudrelay.cancelSignIn")}
              </Button>
            ) : (
              !browserAvailable && (
                <p className="text-sm text-fg-2">
                  {t("cloudrelay.browserUnavailable")}
                </p>
              )
            )}
          </>
        )
      )}
    </div>
  );

  return (
    <DialogContent className="max-w-md" zIndex="top">
      <DialogHeader>
        <DialogTitle>
          {switching
            ? t("cloudrelay.switchAccount", "切换账号")
            : t("cloudrelay.signInTitle")}
        </DialogTitle>
        <DialogDescription className="break-words">
          {switching
            ? t("cloudrelay.switchAccountHint", {
                email: status?.account?.email,
                defaultValue:
                  "切换后，{{email}} 的登录授权会保留在本机，方便你随时切回。",
              })
            : showAccounts
              ? t("cloudrelay.quickSignInHint")
              : connections
                ? copy(
                    "登录后自动同步线路，选择后即可使用。",
                    "Sign in to sync your routes, then select one to connect.",
                  )
                : browserAvailable && status?.phase === "signedOut"
                  ? t("cloudrelay.authorizeOnce")
                  : t("cloudrelay.signInDescription")}
        </DialogDescription>
      </DialogHeader>
      {fields}
      <DialogFooter>
        {canRegister && (
          <Button
            className="mr-auto px-0"
            variant="link"
            type="button"
            disabled={pending}
            onClick={() => {
              setPassword("");
              setError(undefined);
              setRegistering(true);
            }}
          >
            {copy("注册账号", "Create account")}
          </Button>
        )}
        <Button variant="outline" type="button" onClick={onClose}>
          {t(switching ? "common.cancel" : "cloudrelay.later")}
        </Button>
      </DialogFooter>
    </DialogContent>
  );
}
