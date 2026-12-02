import { useState } from "react";
import { Copy } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { copyText } from "@/lib/clipboard";
import { AUTHOR_WECHAT_ID } from "@/lib/crSwitch";

export function AuthorContact() {
  const { t } = useTranslation();
  const [copyStatus, setCopyStatus] = useState<"copied" | "copyFailed" | null>(
    null,
  );

  const copyWechat = async () => {
    setCopyStatus(null);
    try {
      await copyText(AUTHOR_WECHAT_ID);
      setCopyStatus("copied");
    } catch {
      setCopyStatus("copyFailed");
    }
  };

  return (
    <div className="space-y-2">
      <p className="text-sm font-medium text-fg-1">{t("help.contactTitle")}</p>
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-control border border-border bg-subtle px-3 py-2">
        <dl>
          <dt className="text-caption text-fg-2">{t("help.wechatId")}</dt>
          <dd className="select-text font-mono text-sm text-fg-1">
            {AUTHOR_WECHAT_ID}
          </dd>
        </dl>
        <Button
          type="button"
          variant="neutral"
          size="compact"
          onClick={copyWechat}
        >
          <Copy aria-hidden="true" className="size-3.5" />
          {t("help.copyWechat")}
        </Button>
      </div>
      <div role="status" className="text-caption text-fg-2">
        {copyStatus && t(`help.${copyStatus}`)}
      </div>
    </div>
  );
}
