import { useState } from "react";
import { useTranslation } from "react-i18next";
import { CursorHelp } from "./CursorHelp";
import { CursorAgentPanel } from "./CursorAgentPanel";
import { CursorGatewayPanel } from "./CursorGatewayPanel";
import { CursorModelTools } from "./CursorModelTools";
import { CursorProfileImport } from "./CursorProfileImport";
import type { CursorHome } from "./CursorQuickConnect";
import type { Provider } from "@/types";
export type { CursorListProps } from "./CursorQuickConnect";

export function CursorWorkspace({
  providers,
  ...home
}: Omit<CursorHome, "expanded" | "toggle"> & {
  providers: Record<string, Provider>;
}) {
  const { t } = useTranslation();
  // The list and its search stay mounted. Open the extra tools lazily and
  // keep their drafts when the user returns to the list.
  const [open, setOpen] = useState<boolean>();
  const expanded = !!open;
  return (
    <section
      aria-label={t("cursor.workspace")}
      className="flex min-h-0 flex-1 flex-col"
    >
      <CursorAgentPanel
        providers={providers}
        home={{ ...home, expanded, toggle: () => setOpen(!expanded) }}
      >
        {open !== undefined && (
          <>
            <CursorModelTools providers={providers} />
            <CursorProfileImport providers={providers} />
            <CursorGatewayPanel providers={providers} />
            <CursorHelp />
          </>
        )}
      </CursorAgentPanel>
    </section>
  );
}
