export const registrationURL = "https://vpsairobot.com/register";

export interface RegistrationSettings {
  registration_enabled: boolean;
  email_verify_enabled: boolean;
  registration_email_suffix_whitelist?: string[] | null;
  registration_email_domain_quota_enabled?: boolean;
  invitation_code_enabled?: boolean;
  affiliate_enabled?: boolean;
  promo_code_enabled?: boolean;
  enterprise_portal?: boolean;
  backend_mode_enabled?: boolean;
  login_agreement_enabled?: boolean;
  turnstile_enabled?: boolean;
  tencent_captcha_enabled?: boolean;
  aliyun_captcha_enabled?: boolean;
}

export function registrationMode(
  settings: RegistrationSettings,
  passwordAvailable: boolean,
) {
  if (!settings.registration_enabled || settings.backend_mode_enabled)
    return "closed";
  if (
    !passwordAvailable ||
    settings.login_agreement_enabled ||
    settings.turnstile_enabled ||
    settings.tencent_captcha_enabled ||
    settings.aliyun_captcha_enabled
  )
    return "website";
  return "native";
}

// With domain quotas the server can accept an address outside the allowlist.
export function emailAllowed(email: string, settings: RegistrationSettings) {
  const domains = settings.registration_email_suffix_whitelist;
  if (!domains?.length || settings.registration_email_domain_quota_enabled)
    return true;
  const domain = email.split("@")[1]?.toLowerCase();
  return domains.some((entry) => {
    const suffix = entry.trim().toLowerCase().replace(/^@+/, "");
    if (!suffix.startsWith("*.")) return domain === suffix;
    return domain === suffix.slice(2) || domain?.endsWith(suffix.slice(1));
  });
}
