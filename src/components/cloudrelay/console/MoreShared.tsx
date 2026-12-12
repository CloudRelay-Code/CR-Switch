import { Button } from "@/components/ui/button";
import { credits, useCopy } from "@/lib/api/relayConsole";

export function points(value: number) {
  return Number.isFinite(value) ? `${credits(value, 6)}✦` : "—";
}

export function MoreQueryState({
  query,
}: {
  query: { isError: boolean; refetch: () => Promise<unknown> };
}) {
  const t = useCopy();
  return query.isError ? (
    <div className="cr-row cr-error" role="alert">
      {t("加载失败，请重试。", "Could not load data.")}
      <Button
        type="button"
        variant="outline"
        size="sm"
        onClick={() => void query.refetch()}
      >
        {t("重试", "Retry")}
      </Button>
    </div>
  ) : (
    <p className="cr-muted" role="status">
      {t("正在加载…", "Loading…")}
    </p>
  );
}
