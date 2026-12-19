import { useTranslation } from "react-i18next";
import { CursorHelp } from "./CursorHelp";
import { CursorAgentPanel } from "./CursorAgentPanel";
import { CursorGatewayPanel } from "./CursorGatewayPanel";
import { CursorModelTools } from "./CursorModelTools";
import { CursorProfileImport } from "./CursorProfileImport";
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
      <CursorHelp />
      <CursorAgentPanel providers={providers} />
      <CursorModelTools providers={providers} />
      <CursorProfileImport providers={providers} />
      <CursorGatewayPanel providers={providers} />
    </section>
  );
}
