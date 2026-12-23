import { useCallback, useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { api } from "../lib/api";
import type { AppConfig, CacheStats, DnsQueryLog, DnsStats, DnsTakeoverStatus } from "../lib/api";
import { dnsActionLabel } from "../lib/dnsAction";

const buttonClass = "rounded-md border bg-background px-3 py-1.5 text-sm font-medium hover:bg-muted focus-visible:ring-2 focus-visible:ring-primary disabled:opacity-50";
const linkClass = "rounded-sm text-sm text-muted-foreground hover:text-foreground hover:underline focus-visible:ring-2 focus-visible:ring-primary";

export default function Dashboard() {
  const [stats, setStats] = useState<DnsStats | null>(null);
  const [proxy, setProxy] = useState<AppConfig["proxy"] | null>(null);
  const [takeover, setTakeover] = useState<DnsTakeoverStatus | null>(null);
  const [cache, setCache] = useState<CacheStats | null>(null);
  const [logs, setLogs] = useState<DnsQueryLog[] | null>(null);
  const [refreshFailed, setRefreshFailed] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const request = useRef(0);

  const refresh = useCallback(async () => {
    const id = ++request.current;
    const [nextStats, nextTakeover, nextCache, nextLogs] = await Promise.allSettled([
      api.getStats(), api.getDnsTakeoverStatus(), api.getCacheStats(), api.getLogs(5),
    ]);
    if (request.current !== id) return;
    setStats(nextStats.status === "fulfilled" ? nextStats.value : null);
    setTakeover(nextTakeover.status === "fulfilled" ? nextTakeover.value : null);
    setCache(nextCache.status === "fulfilled" ? nextCache.value : null);
    setLogs(nextLogs.status === "fulfilled" ? nextLogs.value : null);
    setRefreshFailed([nextStats, nextTakeover, nextCache, nextLogs].some((result) => result.status === "rejected"));
  }, []);

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      await refresh();
      if (active) timer = setTimeout(poll, 2000);
    };
    void api.getConfig().then(({ proxy }) => {
      if (active) setProxy(proxy);
    }).catch(() => {});
    void poll();
    return () => {
      active = false;
      clearTimeout(timer);
      request.current++;
    };
  }, [refresh]);

  const runAction = async (action: () => Promise<void>, label: string) => {
    setBusy(true);
    setActionError(null);
    try {
      await action();
    } catch (error) {
      setActionError(`${label}失败：${error}`);
    } finally {
      await refresh();
      setBusy(false);
    }
  };

  const running = stats?.is_running;
  const serviceStatus = running === undefined ? "状态未能确认" : running ? "运行中" : "已停止";
  const takeoverStatus = !takeover ? "状态未能确认" : takeover.active ? "已接管" : "未接管";
  const takeoverWarning = running && takeover?.enabled && !takeover.active;
  const address = proxy && `${proxy.listen_address.includes(":") && !proxy.listen_address.startsWith("[") ? `[${proxy.listen_address}]` : proxy.listen_address}:${proxy.listen_port}`;
  const protocol = proxy?.protocol === "both" ? "UDP + TCP" : proxy?.protocol.toUpperCase();
  const metrics = [
    { label: "本次查询数", value: stats?.total_queries.toLocaleString() ?? "—" },
    { label: "平均上游延迟", value: stats && stats.avg_latency > 0 ? `${stats.avg_latency.toFixed(1)} ms` : "—" },
    { label: "缓存命中率", value: !cache ? "—" : cache.max_size === 0 ? "已关闭" : cache.total_queries ? `${(cache.hit_rate * 100).toFixed(1)}%` : "—" },
  ];

  return (
    <div className="mx-auto max-w-4xl space-y-6">
      <h1 className="text-xl font-semibold">DNS 概览</h1>
      {actionError && <p role="alert" className="rounded-md border border-destructive/40 px-4 py-3 text-sm text-destructive">{actionError}</p>}
      {refreshFailed && <p role="status" className="text-sm text-muted-foreground">部分状态暂不可用，稍后会自动重试。</p>}

      <section aria-labelledby="dns-service-title" className="rounded-xl border bg-card px-4 py-4 sm:px-5">
        <div className="flex items-center justify-between gap-3">
          <h2 id="dns-service-title" className="font-semibold">DNS 服务</h2>
          <button
            type="button"
            className={buttonClass}
            disabled={busy || running === undefined}
            onClick={() => void (running ? runAction(api.stopServer, "停止服务") : runAction(api.startServer, "启动服务"))}
          >
            {busy ? "处理中…" : running ? "停止服务" : "启动服务"}
          </button>
        </div>
        <dl className="mt-3 divide-y text-sm">
          <div className="flex flex-wrap justify-between gap-x-4 gap-y-1 py-2">
            <dt className="text-muted-foreground">服务状态</dt>
            <dd>{serviceStatus}</dd>
          </div>
          <div className="flex flex-wrap justify-between gap-x-4 gap-y-1 py-2">
            <dt className="text-muted-foreground">系统 DNS</dt>
            <dd className={takeoverWarning ? "font-medium text-destructive" : undefined}>{takeoverStatus}</dd>
          </div>
          <div className="flex flex-wrap justify-between gap-x-4 gap-y-1 py-2">
            <dt className="text-muted-foreground">{running ? "监听地址" : "配置的监听地址"}</dt>
            <dd className="break-all"><span className="font-mono">{address ?? "—"}</span>{protocol && <span className="ml-2 text-muted-foreground">{protocol}</span>}</dd>
          </div>
        </dl>
        {takeoverWarning && <p className="mt-2 text-xs text-muted-foreground">已启用接管，但当前未接管系统 DNS。<Link to="/settings" className="ml-2 underline">检查 DNS 设置</Link></p>}
      </section>

      <dl aria-label="解析统计" className="grid grid-cols-3 gap-2 border-y px-1 py-4 sm:gap-6 sm:px-5">
        {metrics.map(({ label, value }) => (
          <div key={label} className="min-w-0">
            <dt className="text-xs text-muted-foreground sm:text-sm">{label}</dt>
            <dd className="mt-1 break-words text-base font-semibold tabular-nums sm:text-xl">{value}</dd>
          </div>
        ))}
      </dl>

      <section aria-labelledby="recent-queries-title" className="rounded-xl border bg-card">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b px-4 py-3 sm:px-5">
          <h2 id="recent-queries-title" className="font-semibold">最近查询</h2>
          <Link to="/logs" className={linkClass}>查看全部</Link>
        </div>
        {logs?.length ? (
          <table className="w-full table-fixed text-sm">
            <thead className="text-xs text-muted-foreground">
              <tr>
                <th scope="col" className="px-4 py-2 text-left font-medium sm:px-5">域名</th>
                <th scope="col" className="w-20 px-2 py-2 text-left font-medium">结果</th>
                <th scope="col" className="w-24 px-4 py-2 text-right font-medium sm:px-5">耗时</th>
              </tr>
            </thead>
            <tbody className="divide-y border-t">
              {logs.map((log) => (
                <tr key={log.id}>
                  <td className="truncate px-4 py-2.5 sm:px-5" title={log.domain}>{log.domain}</td>
                  <td className={`truncate px-2 py-2.5 ${log.action === "failed" ? "font-medium text-destructive" : "text-muted-foreground"}`}>{dnsActionLabel(log.action)}</td>
                  <td className="whitespace-nowrap px-4 py-2.5 text-right text-muted-foreground tabular-nums sm:px-5">{log.latency_ms} ms</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <p className="px-4 py-5 text-sm text-muted-foreground sm:px-5">
            {logs ? "暂无查询记录。" : refreshFailed ? "暂时无法读取查询记录。" : "正在读取查询记录…"}
          </p>
        )}
      </section>
      <button type="button" className={buttonClass} disabled={busy || !cache || cache.max_size === 0}
        onClick={() => void runAction(api.clearCache, "清空缓存")}>清空缓存</button>
    </div>
  );
}
