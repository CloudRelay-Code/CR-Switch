import type { TFunction } from "i18next";
import authorWechat from "@/config/crSwitchAuthorWechat.txt?raw";
import repository from "@/config/crSwitchRepository.txt?raw";

export const REPOSITORY_URL = repository.trim();
export const RELEASES_URL = "https://cr-switch-download.cloudrelay.cn/";
export const USER_GUIDE_URL = "https://vpsairobot.com/docs/tools/cr-switch";
export const AUTHOR_WECHAT_ID = authorWechat.trim();

export function authorContactHint(t: TFunction) {
  return t("help.contactHint", {
    wechatId: AUTHOR_WECHAT_ID,
    defaultValue: "如需帮助，请在微信搜索 {{wechatId}} 联系 CR-Switch 作者。",
  });
}

export function authorContactToastOptions(t: TFunction, detail?: string) {
  const contact = authorContactHint(t);
  return {
    description: detail ? `${detail}\n\n${contact}` : contact,
    duration: 8000,
    closeButton: true,
    classNames: { description: "whitespace-pre-line break-words" },
  };
}
