import { Fragment, useState } from "react";
import { Button } from "@/components/ui/button";
import { TablePagination } from "@/components/usage/TablePagination";
import { useConsoleQuery, useCopy } from "@/lib/api/relayConsole";
import { supportText, type SupportSummary } from "./SupportPrivacy";
import {
  credits,
  diagnosis,
  usagePrefill,
  type UsageError,
  type UsageFilters,
  type UsageLog,
  type UsageProps,
} from "./UsageData";

type RecordRow = UsageLog | UsageError;
type RecordsPage = { items: RecordRow[]; total: number; pages: number };

export function UsageRecords({
  status,
  navigate,
  filters,
  errors,
  selectModel,
}: UsageProps & {
  filters: UsageFilters;
  errors: boolean;
  selectModel: (model: string) => void;
}) {
  const t = useCopy();
  const [page, setPage] = useState(0);
  const [expanded, setExpanded] = useState<number>();
  const query = useConsoleQuery<RecordsPage>(
    status,
    errors ? "/usage/errors" : "/usage",
    { ...filters, page: page + 1, page_size: 20 },
  );
  if (query.isError)
    return (
      <div className="cr-row flex-wrap" role="alert">
        <p className="cr-error">
          {errors
            ? t(
                "无法读取错误记录。站点可能未开放错误查询。",
                "Could not load errors. The site may have disabled this view.",
              )
            : t("请求明细加载失败。", "Could not load requests.")}
        </p>
        <Button
          size="sm"
          variant="outline"
          onClick={() => void query.refetch()}
        >
          {t("重试", "Retry")}
        </Button>
      </div>
    );
  if (!query.data)
    return (
      <p className="cr-muted" role="status">
        {t("正在加载记录…", "Loading records…")}
      </p>
    );
  const { items, total, pages } = query.data;
  if (!items?.length && !page)
    return (
      <p className="cr-muted">
        {errors
          ? t("所选范围没有错误记录。", "No errors in this range.")
          : t("所选范围没有请求记录。", "No requests in this range.")}
      </p>
    );
  return (
    <>
      <div className="cr-scroll">
        <table className="cr-table tabular-nums">
          <thead>
            <tr>
              <th>{t("请求时间", "Time")}</th>
              <th>{t("模型 / Key", "Model / key")}</th>
              <th>
                {errors
                  ? t("错误原因", "Error")
                  : t("实际扣费", "Actual charge")}
              </th>
              <th>
                <span className="sr-only">{t("操作", "Actions")}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {items.map((row) => {
              const error = "status_code" in row;
              const name = error
                ? row.key_name
                : row.api_key?.name ||
                  status.keys.find((k) => k.id === String(row.api_key_id))
                    ?.name ||
                  `#${row.api_key_id}`;
              const open = expanded === row.id;
              return (
                <Fragment key={row.id}>
                  <tr>
                    <td>
                      <time dateTime={row.created_at}>
                        {new Date(row.created_at).toLocaleString()}
                      </time>
                    </td>
                    <td>
                      <div className="max-w-56 truncate">
                        {supportText(row.model || "—")}
                      </div>
                      <div className="cr-muted max-w-56 truncate">
                        {supportText(name || "—")}
                      </div>
                    </td>
                    <td>
                      {error ? (
                        <span className="text-danger-text">
                          {row.status_code || "—"} · {diagnosis(row, t).label}
                        </span>
                      ) : (
                        <span className="font-medium">
                          {credits(row.actual_cost)}
                        </span>
                      )}
                    </td>
                    <td>
                      <Button
                        variant="ghost"
                        size="sm"
                        aria-expanded={open}
                        onClick={() => setExpanded(open ? undefined : row.id)}
                      >
                        {open ? t("收起", "Hide") : t("详情", "Details")}
                      </Button>
                    </td>
                  </tr>
                  {open && (
                    <tr>
                      <td colSpan={4} className="bg-subtle">
                        <div className="cr-stack whitespace-normal py-1 text-left [overflow-wrap:anywhere]">
                          {error ? (
                            <ErrorDetail
                              status={status}
                              navigate={navigate}
                              row={row}
                            />
                          ) : (
                            <RequestDetail row={row} />
                          )}
                          <div className="cr-row">
                            {error &&
                              !filters.model &&
                              row.model &&
                              supportText(row.model) === row.model && (
                                <Button
                                  variant="outline"
                                  size="sm"
                                  onClick={() => selectModel(row.model)}
                                >
                                  {t("只看此模型", "Filter by this model")}
                                </Button>
                              )}
                            <TicketLink
                              status={status}
                              navigate={navigate}
                              row={row}
                            />
                          </div>
                        </div>
                      </td>
                    </tr>
                  )}
                </Fragment>
              );
            })}
          </tbody>
        </table>
      </div>
      <TablePagination
        page={page}
        totalPages={pages}
        total={total}
        onPageChange={(next) => {
          setPage(next);
          setExpanded(undefined);
        }}
      />
    </>
  );
}

function TicketLink({
  status,
  navigate,
  row,
}: UsageProps & { row: RecordRow }) {
  const t = useCopy();
  const summary = useConsoleQuery<SupportSummary>(status, "/support/summary");
  if (summary.isError)
    return (
      <Button
        size="sm"
        variant="link"
        className="self-start px-0"
        onClick={() => void summary.refetch()}
      >
        {t("重新检查工单权限", "Check support access again")}
      </Button>
    );
  if (summary.data?.enabled !== true) return null;
  return (
    <Button
      size="sm"
      variant="outline"
      onClick={() => navigate("support", usagePrefill(row, t))}
    >
      {t("填写工单", "Draft a ticket")}
    </Button>
  );
}

function Facts({
  rows,
}: {
  rows: [string, string | number | null | undefined][];
}) {
  return (
    <dl className="grid grid-cols-[repeat(auto-fit,minmax(10rem,1fr))] gap-x-4 gap-y-2">
      {rows.map(
        ([label, value]) =>
          value != null &&
          value !== "" && (
            <div key={label} className="min-w-0">
              <dt className="cr-muted">{label}</dt>
              <dd className="select-text">
                {typeof value === "string"
                  ? supportText(value)
                  : value.toLocaleString()}
              </dd>
            </div>
          ),
      )}
    </dl>
  );
}

function RequestDetail({ row }: { row: UsageLog }) {
  const t = useCopy();
  return (
    <Facts
      rows={[
        [t("云端用量 ID", "Cloud usage ID"), `#${row.id}`],
        [t("请求 ID", "Request ID"), row.request_id],
        [t("请求模型", "Requested model"), row.model],
        [t("响应模型", "Response model"), row.response_model],
        [t("接口", "Endpoint"), row.inbound_endpoint],
        [
          t("分组", "Group"),
          row.group?.name || (row.group_id ? `#${row.group_id}` : undefined),
        ],
        [
          t("扣费方式", "Billed to"),
          row.billing_type === 1
            ? t("订阅", "Subscription")
            : row.billing_type === 0
              ? t("余额", "Balance")
              : "—",
        ],
        [t("标准费用", "Standard cost"), credits(row.total_cost)],
        [
          t("倍率", "Multiplier"),
          row.rate_multiplier != null ? `${row.rate_multiplier}×` : undefined,
        ],
        [t("实际扣费", "Actual charge"), credits(row.actual_cost)],
        [t("输入 Tokens", "Input tokens"), row.input_tokens],
        [t("输出 Tokens", "Output tokens"), row.output_tokens],
        [t("缓存写入 Tokens", "Cache write tokens"), row.cache_creation_tokens],
        [t("缓存读取 Tokens", "Cache read tokens"), row.cache_read_tokens],
        [t("图片数", "Images"), row.image_count || undefined],
        [
          t("请求类型", "Request type"),
          row.request_type ||
            (row.stream ? t("流式", "Streaming") : t("普通", "Standard")),
        ],
        [
          t("首字耗时", "First token"),
          row.first_token_ms != null ? `${row.first_token_ms} ms` : undefined,
        ],
        [
          t("总耗时", "Duration"),
          row.duration_ms != null ? `${row.duration_ms} ms` : undefined,
        ],
      ]}
    />
  );
}

function ErrorDetail({
  status,
  navigate,
  row,
}: UsageProps & { row: UsageError }) {
  const t = useCopy();
  const detail = useConsoleQuery<UsageError>(status, `/usage/errors/${row.id}`);
  const error = detail.data ?? row;
  const { action } = diagnosis(error, t);
  const advice = {
    pay: t(
      "先检查余额和 Key 限额。余额不足时再充值。",
      "Check your balance and key limits. Top up if your balance is low.",
    ),
    key: t(
      "检查 Key 是否有效、已启用，并确认客户端正在使用它。",
      "Check that the key is active, unexpired and selected in your client.",
    ),
    group: t(
      "检查分组是否支持该模型。线路繁忙时可以稍后重试。",
      "Check model availability in your group. If routes are busy, try again later.",
    ),
    wait: t(
      "请降低并发，稍后重试。",
      "Reduce concurrency and try again later.",
    ),
    params: t(
      "检查模型名、接口路径和请求参数是否匹配。",
      "Check the model name, endpoint and request parameters.",
    ),
    support: t(
      "如果问题持续，请记录下方的云端错误 ID 并联系支持。",
      "If the issue persists, share the cloud error ID below with support.",
    ),
  };
  return (
    <>
      <p>{supportText(error.message || "")}</p>
      <div className="cr-row flex-wrap">
        <span>{advice[action]}</span>
        {action === "pay" && (
          <Button size="sm" onClick={() => navigate("wallet", "pay")}>
            {t("去充值", "Top up")}
          </Button>
        )}
        {(action === "key" || action === "pay") && (
          <Button size="sm" variant="outline" onClick={() => navigate("keys")}>
            {t("检查或更换 Key", "Check or change key")}
          </Button>
        )}
        {action === "group" &&
          (status.canChangeGroup ? (
            <Button
              size="sm"
              variant="outline"
              onClick={() => navigate("keys")}
            >
              {t("去换分组", "Change group")}
            </Button>
          ) : (
            <Button
              size="sm"
              variant="outline"
              onClick={() => navigate("channels")}
            >
              {t("查看可用分组", "View groups")}
            </Button>
          ))}
      </div>
      <Facts
        rows={[
          [t("云端错误 ID", "Cloud error ID"), `#${error.id}`],
          [t("模型", "Model"), error.model],
          [t("接口", "Endpoint"), error.inbound_endpoint],
          [t("分组", "Group"), error.group_name],
          [t("上游状态码", "Upstream status"), error.upstream_status_code],
        ]}
      />
      {detail.isError ? (
        <div className="cr-row cr-error" role="alert">
          {t("更多错误详情加载失败。", "Could not load further details.")}
          <Button
            variant="outline"
            size="sm"
            onClick={() => void detail.refetch()}
          >
            {t("重试", "Retry")}
          </Button>
        </div>
      ) : detail.isPending ? (
        <p role="status" className="cr-muted">
          {t("正在加载详情…", "Loading details…")}
        </p>
      ) : (
        error.error_body && (
          <details>
            <summary className="cursor-pointer text-fg-2">
              {t("错误响应（仅在此查看）", "Error response (view only)")}
            </summary>
            <pre className="max-h-40 select-text overflow-auto whitespace-pre-wrap break-all py-2 text-xs">
              {supportText(error.error_body.slice(0, 8000))}
            </pre>
          </details>
        )
      )}
    </>
  );
}
