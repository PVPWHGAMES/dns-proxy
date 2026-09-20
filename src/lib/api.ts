import { invoke } from "@tauri-apps/api/core";

export type DnsProtocol = "udp" | "tcp" | "doh" | "dot";
export type DnsStrategy = "sequential" | "fastest" | "load_balance" | "parallel";
export type RuleType = "exact" | "wildcard" | "regex" | "blocklist";
export type RuleAction = "forward" | "allow" | "block" | "block_null" | "block_nxdomain" | "cache";

export interface DnsServer {
  name: string;
  ip: string;
  port: number;
  enabled: boolean;
  protocol: DnsProtocol;
  doh_url?: string;
  group: string;
}

export interface ServerGroup {
  name: string;
  description: string;
}

export interface ProxyConfig {
  listen_address: string;
  listen_port: number;
  protocol: string;
  cache_size: number;
  cache_ttl: number;
  block_ipv6: boolean;
  default_group: string;
  /** 启动服务时把系统网卡 DNS 指向本代理，停止/退出时还原 */
  takeover_system_dns: boolean;
  /** DoH 主机名的引导解析服务器（系统 DNS 已指向本程序时不能再走系统解析器） */
  bootstrap_dns: string[];
}

export interface Rule {
  name: string;
  pattern: string;
  rule_type: RuleType;
  action: RuleAction;
  target?: string;
  enabled: boolean;
  priority: number;
}

export type SubscriptionType = "blocklist" | "geosite";

export interface Subscription {
  name: string;
  url: string;
  enabled: boolean;
  rules: string[];
  last_updated?: string;
  sub_type: SubscriptionType;
  target_group?: string;
}

export interface LogConfig {
  level: string;
  file?: string;
}

export interface EcsConfig {
  enabled: boolean;
  client_ip?: string;
  ipv4_source_mask: number;
  ipv6_source_mask: number;
}

export interface AppConfig {
  proxy: ProxyConfig;
  upstream: DnsServer[];
  rules: Rule[];
  subscriptions: Subscription[];
  subscription_update_interval: number;
  latency_test_interval: number;
  start_minimized: boolean;
  /** 应用界面字体 */
  app_font: string;
  /** 登录后延迟启动 DNS 服务的秒数，0 表示立即启动 */
  startup_delay_seconds: number;
  /** DNS 服务定时重启间隔（小时），0 表示禁用 */
  dns_restart_interval_hours: number;
  log: LogConfig;
  strategy: DnsStrategy;
  server_groups: ServerGroup[];
  ecs: EcsConfig;
}

export interface DnsQueryLog {
  id: number;
  timestamp: string;
  domain: string;
  query_type: string;
  response: string;
  upstream: string;
  latency_ms: number;
  action: string;
  group: string;
}

export interface DnsStats {
  total_queries: number;
  blocked_queries: number;
  cached_queries: number;
  avg_latency: number;
  is_running: boolean;
}

/** 查询日志筛选条件，过滤在后端做，分页总数才与搜索结果一致 */
export interface LogQueryParams {
  offset: number;
  limit: number;
  /** 域名关键字，大小写不敏感；空串表示不筛 */
  keyword?: string;
  /** 状态，"all" 表示不筛 */
  action?: string;
  /** 查询类型，"all" 表示不筛 */
  queryType?: string;
}

/** 一页查询日志 */
export interface LogPage {
  /** 命中筛选条件的总条数（按整段缓冲区统计） */
  total: number;
  /** 缓冲区当前保留的条数 */
  retained: number;
  /** 缓冲区容量上限，即最多保留最近多少条 */
  capacity: number;
  logs: DnsQueryLog[];
}

export interface DnsLatencyResult {
  name: string;
  ip: string;
  latency_ms?: number;
  error?: string;
}

export interface TimeBucket {
  time: string;
  total: number;
  blocked: number;
  cached: number;
}

export interface DomainStat {
  domain: string;
  count: number;
}

export interface LatencyDistribution {
  range: string;
  count: number;
}

export interface TrafficStats {
  timeline: TimeBucket[];
  top_domains: DomainStat[];
  latency_dist: LatencyDistribution[];
  total_queries: number;
  queries_per_second: number;
}

export interface CacheStats {
  total_queries: number;
  cache_hits: number;
  cache_misses: number;
  hit_rate: number;
  current_size: number;
  max_size: number;
}

export interface PoolStats {
  dot_idle_connections: number;
  dot_hosts: number;
  udp_channels: number;
}

export interface MemoryInfo {
  memory_mb: number;
  virtual_memory_mb: number;
}

export interface DnsTakeoverAdapter {
  /** Windows 接口索引，可与系统网络设置对应 */
  if_index: number;
  /** Windows 网卡描述 */
  alias: string;
  /** 接管前的 IPv4 DNS；null 表示自动获取 */
  v4: string[] | null;
  /** 接管前的 IPv6 DNS，仅供记录 */
  v6: string[];
}

export interface DnsTakeoverStatus {
  /** 当前是否已接管系统 DNS */
  active: boolean;
  /** 接管前各网卡的原始配置摘要，兼容旧状态 */
  detail: string;
  /** 已纳入本次接管的网卡快照 */
  adapters: DnsTakeoverAdapter[];
  /** 配置项：启动服务时是否自动接管 */
  enabled: boolean;
}

export const api = {
  async getConfig(): Promise<AppConfig> {
    return await invoke("get_config");
  },

  async saveConfig(config: AppConfig): Promise<void> {
    return await invoke("save_config", { newConfig: config });
  },

  async saveAppSettings(config: AppConfig): Promise<void> {
    return await invoke("save_app_settings", { newConfig: config });
  },

  async startServer(): Promise<void> {
    return await invoke("start_server");
  },

  async stopServer(): Promise<void> {
    return await invoke("stop_server");
  },

  async getServerStatus(): Promise<boolean> {
    return await invoke("get_server_status");
  },

  async getStats(): Promise<DnsStats> {
    return await invoke("get_stats");
  },

  async getLogs(limit?: number): Promise<DnsQueryLog[]> {
    return await invoke("get_logs", { limit });
  },

  async getLogsSince(sinceId: number): Promise<DnsQueryLog[]> {
    return await invoke("get_logs_since", { sinceId });
  },

  /** 按条件分页取日志（新到旧） */
  async getLogsPage(params: LogQueryParams): Promise<LogPage> {
    return await invoke("get_logs_page", {
      offset: params.offset,
      limit: params.limit,
      keyword: params.keyword ?? "",
      action: params.action ?? "all",
      queryType: params.queryType ?? "all",
    });
  },

  async clearLogs(): Promise<void> {
    return await invoke("clear_logs");
  },

  async clearCache(): Promise<void> {
    return await invoke("clear_cache");
  },

  async getTrafficStats(): Promise<TrafficStats> {
    return await invoke("get_traffic_stats");
  },

  async getCacheStats(): Promise<CacheStats> {
    return await invoke("get_cache_stats");
  },

  async getPoolStats(): Promise<PoolStats> {
    return await invoke("get_pool_stats");
  },

  async getMemoryUsage(): Promise<MemoryInfo> {
    return await invoke("get_memory_usage");
  },

  async updateSubscriptions(): Promise<string> {
    return await invoke("update_subscriptions");
  },

  async testDnsLatency(): Promise<DnsLatencyResult[]> {
    return await invoke("test_dns_latency");
  },

  async getLatencyResults(): Promise<[DnsLatencyResult[], string | null]> {
    return await invoke("get_latency_results");
  },

  // 系统 DNS 接管
  async getDnsTakeoverStatus(): Promise<DnsTakeoverStatus> {
    return await invoke("get_dns_takeover_status");
  },

  async restoreSystemDns(): Promise<string> {
    return await invoke("restore_system_dns");
  },

  // 程序自启动（Windows 注册表）
  async isAutostartEnabled(): Promise<boolean> {
    return await invoke("is_autostart_enabled");
  },

  async setAutostart(enabled: boolean): Promise<void> {
    return await invoke("set_autostart", { enabled });
  },
};
