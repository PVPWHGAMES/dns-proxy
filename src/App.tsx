import { useEffect, useRef } from "react";
import { BrowserRouter as Router, Routes, Route } from "react-router-dom";
import { version } from "../package.json";
import Layout from "./components/Layout";
import Dashboard from "./pages/Dashboard";
import Settings from "./pages/Settings";
import AppSettings from "./pages/AppSettings";
import Logs from "./pages/Logs";

import About from "./pages/About";

const releaseNotesVersion = "1.3.0";

function App() {
  const notes = useRef<HTMLDialogElement>(null);
  const notesKey = `dns-proxy:release-notes:${version}`;

  useEffect(() => {
    const dialog = notes.current;
    if (version === releaseNotesVersion && dialog && !dialog.open && localStorage.getItem(notesKey) !== "dismissed") {
      dialog.showModal();
    }
  }, [notesKey]);

  return (
    <Router>
      <Layout>
        <Routes>
          <Route path="/" element={<Dashboard />} />
          <Route path="/settings" element={<Settings />} />
          <Route path="/app-settings" element={<AppSettings />} />
          <Route path="/logs" element={<Logs />} />
          <Route path="/about" element={<About />} />
        </Routes>
      </Layout>
      <dialog
        ref={notes}
        aria-labelledby="release-notes-title"
        onClose={() => localStorage.setItem(notesKey, "dismissed")}
        className="m-auto max-h-[85vh] w-[calc(100%-2rem)] max-w-lg overflow-auto rounded-xl border bg-card p-6 text-foreground shadow-xl backdrop:bg-black/50"
      >
        <h2 id="release-notes-title" className="text-xl font-semibold">DNSProxy {version} 更新说明</h2>
        <ul className="mt-4 list-disc space-y-2 pl-5 text-sm text-muted-foreground">
          <li>新增运行模式切换：默认独立接管系统 DNS，也可作为 FlowZ 等软件的本地 DNS 上游。</li>
          <li>简化首页，保留服务状态、解析统计和最近查询；查询日志新增客户端 UDP / TCP 标记。</li>
          <li>支持配置缓存容量和 TTL 上限，并优化缓存命中及日志写入。</li>
          <li>支持为指定域名仅返回 IPv4，并从日志快捷设置。</li>
          <li>支持导入本地界面字体；改进 UDP 套接字异常后的自动恢复，以及接管进程异常退出后的 DNS 还原。</li>
        </ul>
        <form method="dialog" className="mt-6 flex justify-end">
          <button type="submit" autoFocus className="rounded-md bg-primary px-4 py-2 text-sm font-medium text-primary-foreground hover:opacity-90">知道了</button>
        </form>
      </dialog>
    </Router>
  );
}

export default App;
