pub mod bootstrap;
pub mod cache;
pub mod ecs;
pub mod handler;
pub mod pool;
pub mod server;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ClientProtocol {
    Udp,
    Tcp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DnsQueryLog {
    pub id: u64,
    pub timestamp: String,
    pub domain: String,
    pub query_type: String,
    pub client_protocol: ClientProtocol,
    pub response: String,
    pub upstream: String,
    pub latency_ms: u64,
    pub action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DnsStats {
    pub total_queries: u64,
    pub blocked_queries: u64,
    pub cached_queries: u64,
    pub avg_latency: f64,
    pub is_running: bool,
}

// 重新导出流量统计类型
pub use handler::{DomainStat, LatencyDistribution, LogFilter, LogPage, TimeBucket, TrafficStats};

// 重新导出缓存统计类型
pub use cache::CacheStats;

// 重新导出连接池统计类型
pub use pool::PoolStats;
