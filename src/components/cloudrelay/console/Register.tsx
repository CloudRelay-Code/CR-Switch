import { useEffect, useRef, useState, type FormEvent } from "react";
import { ExternalLink } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  publicRequest,
  registerAccount,
  useCopy,
} from "@/lib/api/relayConsole";
import { settingsApi } from "@/lib/api/settings";
import {
  emailAllowed,
  registrationMode,
  registrationURL,
  type RegistrationSettings,
} from "./RegisterPolicy";

interface RegisterProps {
  initialEmail: string;
  passwordAvailable: boolean;
  onBack: (email: string) => void;
}

export function Register({
  initialEmail,
  passwordAvailable,
  onBack,
}: RegisterProps) {
  const copy = useCopy();
  const [settings, setSettings] = useState<RegistrationSettings | null>();
  const [attempt, setAttempt] = useState(0);
  const [email, setEmail] = useState(initialEmail);
  const [code, setCode] = useState("");
  const [countdown, setCountdown] = useState(0);
  const [pending, setPending] = useState<"send" | "register" | "website">();
  const [error, setError] = useState("");
  const [registered, setRegistered] = useState(false);
  const emailInput = useRef<HTMLInputElement>(null);
  const address = email.trim();
  const mode = settings && registrationMode(settings, passwordAvailable);

  const fields: { name: string; label: string; required?: boolean }[] = [];
  if (settings?.enterprise_portal) {
    fields.push({
      name: "enterprise_code",
      label: copy("企业注册码", "Enterprise code"),
      required: true,
    });
  } else {
    if (settings?.invitation_code_enabled) {
      fields.push({
        name: "invitation_code",
        label: copy("邀请码", "Invitation code"),
        required: true,
      });
    } else if (settings?.affiliate_enabled) {
      fields.push({
        name: "aff_code",
        label: copy("推广码（选填）", "Referral code (optional)"),
      });
    }
    if (settings?.promo_code_enabled) {
      fields.push({
        name: "promo_code",
        label: copy("优惠码（选填）", "Promo code (optional)"),
      });
    }
  }

  useEffect(() => {
    let current = true;
    publicRequest<RegistrationSettings>("GET", "/settings/public").then(
      (result) => {
        if (current) setSettings(result);
      },
      () => {
        if (current) setSettings(null);
      },
    );
    return () => {
      current = false;
    };
  }, [attempt]);

  useEffect(() => {
    if (countdown <= 0) return;
    const timer = window.setTimeout(() => setCountdown(countdown - 1), 1000);
    return () => window.clearTimeout(timer);
  }, [countdown]);

  function checkEmail() {
    if (!settings || mode !== "native" || !emailInput.current?.reportValidity())
      return false;
    if (!emailAllowed(address, settings)) {
      setError(
        copy(
          "该邮箱域名暂不支持注册。",
          "This email domain is not eligible for registration.",
        ),
      );
      return false;
    }
    return true;
  }

  async function sendCode() {
    if (
      pending ||
      countdown > 0 ||
      !settings?.email_verify_enabled ||
      !checkEmail()
    )
      return;
    setPending("send");
    setError("");
    try {
      const response = await publicRequest<{ countdown: number }>(
        "POST",
        "/auth/send-verify-code",
        { email: address },
      );
      setCountdown(
        Number.isFinite(response.countdown) ? response.countdown : 60,
      );
      setCode("");
    } catch (failure) {
      setError(
        failure === "rateLimited"
          ? copy(
              "发送过于频繁，请稍后再试。",
              "Too many requests. Try again later.",
            )
          : copy(
              "验证码发送失败，请检查邮箱或稍后重试。",
              "Could not send the code. Check your email address or try later.",
            ),
      );
    } finally {
      setPending(undefined);
    }
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending || registered || !settings || !checkEmail()) return;
    const form = new FormData(event.currentTarget);
    const password = String(form.get("password") ?? "");
    if (password.length < 6)
      return setError(copy("密码至少 6 位。", "Use at least 6 characters."));
    if (password !== form.get("confirm"))
      return setError(
        copy("两次输入的密码不一致。", "Passwords do not match."),
      );
    if (settings.email_verify_enabled && !/^\d{6}$/.test(code))
      return setError(
        copy("请输入 6 位邮箱验证码。", "Enter the 6-digit email code."),
      );
    const extra: Record<string, string> = {};
    for (const { name, required, label } of fields) {
      const value = String(form.get(name) ?? "").trim();
      if (required && !value)
        return setError(
          copy(`请填写${label}。`, `Enter the ${label.toLowerCase()}.`),
        );
      if (value) extra[name] = value;
    }
    setPending("register");
    setError("");
    try {
      // Rust consumes the returned session and notifies the app. Closing here would cancel login.
      await registerAccount({
        email: address,
        password,
        ...(settings.email_verify_enabled && { verify_code: code }),
        ...extra,
      });
      setCode("");
      setRegistered(true);
    } catch (failure) {
      setError(
        failure === "rateLimited"
          ? copy(
              "注册过于频繁，请稍后重试。",
              "Too many attempts. Try again later.",
            )
          : copy(
              "未能完成注册或自动登录。请检查注册信息。若账号已创建，请返回登录，无需再次注册。",
              "Registration or automatic sign-in could not be completed. Check your details. If the account was created, return to sign in instead of registering again.",
            ),
      );
    } finally {
      setPending(undefined);
    }
  }

  async function openWebsite() {
    setPending("website");
    setError("");
    try {
      await settingsApi.openExternal(registrationURL);
    } catch {
      setError(
        copy("无法打开浏览器，请访问 ", "Could not open the browser. Visit ") +
          registrationURL,
      );
    } finally {
      setPending(undefined);
    }
  }

  return (
    <DialogContent
      className="max-w-md"
      zIndex="top"
      onEscapeKeyDown={(event) => {
        if (pending === "register") event.preventDefault();
      }}
    >
      <DialogHeader>
        <DialogTitle>
          {copy("注册 CloudRelay", "Create a CloudRelay account")}
        </DialogTitle>
        <DialogDescription>
          {mode === "native"
            ? copy(
                "注册成功后自动登录并同步 API Key。",
                "After registration, CR-Switch signs you in and syncs your API keys.",
              )
            : copy(
                "使用邮箱创建账号。",
                "Create your account with an email address.",
              )}
        </DialogDescription>
      </DialogHeader>
      <div className="min-h-0 space-y-3 overflow-y-auto px-6 py-2 text-sm">
        {settings === undefined && (
          <p role="status">
            {copy("正在读取注册设置…", "Loading registration settings…")}
          </p>
        )}
        {settings === null && (
          <div className="flex items-center justify-between gap-2">
            <p role="alert" className="text-danger-text">
              {copy(
                "无法读取注册设置。",
                "Could not load registration settings.",
              )}
            </p>
            <Button
              variant="outline"
              size="sm"
              onClick={() => {
                setSettings(undefined);
                setAttempt(attempt + 1);
                setError("");
              }}
            >
              {copy("重试", "Retry")}
            </Button>
          </div>
        )}
        {mode === "closed" && (
          <p role="status">
            {copy(
              "暂未开放邮箱注册。",
              "Email registration is currently closed.",
            )}
          </p>
        )}
        {mode === "website" && (
          <p>
            {copy(
              "请在网站完成验证或确认条款，注册后返回这里登录。",
              "Complete verification or review the terms on the website, then return here to sign in.",
            )}
          </p>
        )}
        {registered ? (
          <p role="status">
            {copy(
              "注册成功，正在同步账号…",
              "Account created. Syncing your account…",
            )}
          </p>
        ) : (
          mode === "native" &&
          settings && (
            <form
              id="cr-register"
              onSubmit={submit}
              onChange={() => setError("")}
            >
              <fieldset className="min-w-0 space-y-3" disabled={!!pending}>
                <label className="block space-y-1.5 font-medium">
                  {copy("邮箱", "Email")}
                  <Input
                    type="email"
                    autoComplete="username"
                    ref={emailInput}
                    required
                    value={email}
                    onChange={(event) => {
                      setEmail(event.target.value);
                      setCode("");
                    }}
                  />
                </label>
                {settings.email_verify_enabled && (
                  <div className="space-y-1.5">
                    <label className="font-medium" htmlFor="cr-email-code">
                      {copy("邮箱验证码", "Email code")}
                    </label>
                    <div className="flex items-center gap-2">
                      <Input
                        className="min-w-0"
                        id="cr-email-code"
                        autoComplete="one-time-code"
                        inputMode="numeric"
                        maxLength={6}
                        required
                        placeholder={copy("6 位数字", "6 digits")}
                        value={code}
                        onChange={(event) =>
                          setCode(
                            event.target.value.replace(/\D/g, "").slice(0, 6),
                          )
                        }
                      />
                      <Button
                        type="button"
                        variant="outline"
                        disabled={!address || countdown > 0}
                        onClick={sendCode}
                      >
                        {countdown > 0
                          ? copy(
                              `${countdown} 秒后重发`,
                              `Resend in ${countdown}s`,
                            )
                          : pending === "send"
                            ? copy("发送中…", "Sending…")
                            : copy("发送验证码", "Send code")}
                      </Button>
                    </div>
                  </div>
                )}
                <label className="block space-y-1.5 font-medium">
                  {copy("密码", "Password")}
                  <Input
                    type="password"
                    name="password"
                    autoComplete="new-password"
                    required
                    minLength={6}
                    placeholder={copy("至少 6 位", "At least 6 characters")}
                  />
                </label>
                <label className="block space-y-1.5 font-medium">
                  {copy("确认密码", "Confirm password")}
                  <Input
                    type="password"
                    name="confirm"
                    autoComplete="new-password"
                    required
                  />
                </label>
                {fields.map(({ name, label, required }) => (
                  <label key={name} className="block space-y-1.5 font-medium">
                    {label}
                    <Input name={name} required={required} />
                  </label>
                ))}
              </fieldset>
            </form>
          )
        )}
      </div>
      {error && (
        <p
          role="alert"
          className="break-words px-6 pt-1 text-sm text-danger-text"
        >
          {error}
        </p>
      )}
      <DialogFooter>
        <Button
          type="button"
          variant="outline"
          disabled={!!pending}
          onClick={() => onBack(address)}
        >
          {copy("返回登录", "Back to sign in")}
        </Button>
        {mode === "native" && !registered && (
          <Button type="submit" form="cr-register" disabled={!!pending}>
            {pending === "register"
              ? copy("注册中…", "Creating…")
              : copy("注册并登录", "Create account and sign in")}
          </Button>
        )}
        {(mode === "website" || settings === null) && (
          <Button type="button" disabled={!!pending} onClick={openWebsite}>
            <ExternalLink className="size-4" aria-hidden="true" />
            {copy("前往网站注册", "Register on website")}
          </Button>
        )}
      </DialogFooter>
    </DialogContent>
  );
}
