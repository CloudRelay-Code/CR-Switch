import { useTranslation } from "react-i18next";
import type { Provider } from "@/types";

export function CursorWorkspace({
  providers,
}: {
  providers: Record<string, Provider>;
}) {
  const { t } = useTranslation();
  return (
    <section aria-label={t("cursor.workspace")} className="space-y-3">
      {Object.keys(providers).length > 0 && (
        <p className="text-body text-fg-2">{t("cursor.directObservation")}</p>
      )}
    </section>
  );
}
