import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Globe, Loader2 } from "lucide-react";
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

interface CloudRelayLoginDialogProps {
  connections?: boolean;
  open: boolean;
  status: CloudRelayStatus | undefined;
  onClose: () => void;
  onPassword: (email: string, password: string) => Promise<unknown>;
  onTotp: (code: string) => Promise<unknown>;
  onBrowser: () => Promise<unknown>;
  onCancel: () => Promise<unknown>;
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
}: Omit<CloudRelayLoginDialogProps, "open">) {
  const { t } = useTranslation();
  const copy = useCopy();
  const [registering, setRegistering] = useState(false);
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [totp, setTotp] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string>();
  const needsTotp = status?.phase === "totpRequired";
  const browserPending = status?.phase === "browserPending";
  const checking = !status || status.phase === "checking";
  const passwordAvailable = status?.passwordAvailable === true;
  const canRegister = status?.phase === "signedOut" && !status.account;
  const currentError = error ?? status?.error;

  const run = async (action: () => Promise<unknown>) => {
    if (pending) return;
    setPending(true);
    setError(undefined);
    try {
      await action();
    } catch (failure) {
      setError(typeof failure === "string" ? failure : "generic");
    } finally {
      setPending(false);
    }
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (needsTotp) {
      if (!/^\d{6}$/.test(totp)) return;
      void run(() => onTotp(totp));
      setTotp("");
    } else if (email.trim() && password && passwordAvailable) {
      void run(() => onPassword(email.trim(), password));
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
      {(checking || browserPending) && (
        <p role="status" className="flex items-center gap-2 text-sm text-fg-2">
          <Loader2 aria-hidden="true" className="size-4 animate-spin" />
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
            {(needsTotp || passwordAvailable) && (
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
              <>
                {!passwordAvailable && (
                  <p className="text-sm text-fg-2">
                    {t("cloudrelay.passwordUnavailable")}
                  </p>
                )}
                {status?.browserAvailable ||
                status?.capabilitiesKnown === false ? (
                  <Button
                    className="w-full"
                    variant="outline"
                    type="button"
                    disabled={pending}
                    onClick={() => void run(onBrowser)}
                  >
                    <Globe aria-hidden="true" className="size-4" />
                    {t("cloudrelay.signInBrowser")}
                  </Button>
                ) : (
                  <p className="text-sm text-fg-2">
                    {t("cloudrelay.browserUnavailable")}
                  </p>
                )}
              </>
            )}
          </>
        )
      )}
    </div>
  );

  return (
    <DialogContent className="max-w-md" zIndex="top">
      <DialogHeader>
        <DialogTitle>{t("cloudrelay.signInTitle")}</DialogTitle>
        <DialogDescription>
          {connections
            ? copy(
                "登录后自动同步线路，选择后即可使用。",
                "Sign in to sync your routes, then select one to connect.",
              )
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
          {t("cloudrelay.later")}
        </Button>
      </DialogFooter>
    </DialogContent>
  );
}
