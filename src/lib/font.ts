export const FONT_OPTIONS = [
  { value: "Microsoft YaHei", label: "微软雅黑（默认）" },
  { value: "汉仪旗黑65简", label: "汉仪旗黑65简" },
] as const;

/** 兼容早期版本保存的旧字体标识。 */
export function normalizeAppFont(font: string) {
  return font === "Honkai Star Rail" ? "汉仪旗黑65简" : font;
}

const MAX_FONT_BYTES = 20 * 1024 * 1024;
const importedId = /^local-font-[a-f0-9]{32}$/;
const loadedFonts = new Map<string, Promise<FontFace>>();
let fontSelection = 0;

interface ImportedFont {
  value: string;
  label: string;
  bytes: ArrayBuffer;
}

async function fontStore<T>(
  mode: IDBTransactionMode,
  operation: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  const db = await new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open("dns-proxy-fonts", 1);
    request.onupgradeneeded = () => {
      const store = request.result.createObjectStore("fonts", { keyPath: "value" });
      store.createIndex("labels", ["label", "value"]);
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
  try {
    return await new Promise<T>((resolve, reject) => {
      const transaction = db.transaction("fonts", mode);
      const request = operation(transaction.objectStore("fonts"));
      transaction.oncomplete = () => resolve(request.result);
      transaction.onabort = () => reject(transaction.error ?? request.error ?? new Error("字体存储操作已取消"));
    });
  } finally {
    db.close();
  }
}

export async function listImportedFonts(): Promise<Array<Pick<ImportedFont, "value" | "label">>> {
  const fonts: ImportedFont[] = await fontStore("readonly", (store) => {
    const index = store.index("labels");
    return index.getAll();
  });
  return fonts.map(({ value, label }) => ({ value, label }));
}

export async function importAppFont(file: File): Promise<Pick<ImportedFont, "value" | "label">> {
  const extension = file.name.split(".").pop()?.toLowerCase();
  if (!extension || !["ttf", "otf", "woff", "woff2"].includes(extension)) {
    throw new Error("请选择 TTF、OTF、WOFF 或 WOFF2 字体文件");
  }
  if (file.size < 4 || file.size > MAX_FONT_BYTES) throw new Error("字体文件不能为空且不得超过 20 MB");
  const bytes = await file.arrayBuffer();
  const magic = new DataView(bytes).getUint32(0);
  const expected = { ttf: 0x00010000, otf: 0x4f54544f, woff: 0x774f4646, woff2: 0x774f4632 };
  if (magic !== expected[extension as keyof typeof expected]) throw new Error("字体文件内容与扩展名不匹配");

  const value = `local-font-${crypto.randomUUID().replace(/-/g, "")}`;
  const label = file.name.slice(0, -(extension.length + 1)) || file.name;
  const face = await new FontFace(value, bytes).load().catch(() => {
    throw new Error("字体无法加载，文件可能已损坏或不受支持");
  });
  await fontStore("readwrite", (store) => store.add({ value, label, bytes } satisfies ImportedFont));
  document.fonts.add(face);
  loadedFonts.set(value, Promise.resolve(face));
  return { value, label };
}

export async function applyAppFont(font: string) {
  const selection = ++fontSelection;
  const normalized = normalizeAppFont(font);
  let selected: string = FONT_OPTIONS.find((option) => option.value === normalized)?.value ?? "Microsoft YaHei";
  if (importedId.test(normalized)) {
    let pending = loadedFonts.get(normalized);
    if (!pending) {
      pending = (async () => {
        const saved: ImportedFont | undefined = await fontStore("readonly", (store) => store.get(normalized));
        if (!saved) throw new Error("找不到已导入的字体");
        const face = await new FontFace(normalized, saved.bytes).load();
        document.fonts.add(face);
        return face;
      })();
      loadedFonts.set(normalized, pending);
    }
    try {
      await pending;
      selected = normalized;
    } catch {
      loadedFonts.delete(normalized);
    }
  }
  if (selection !== fontSelection) return;
  document.documentElement.style.setProperty("--app-font", `"${selected}", "Microsoft YaHei", sans-serif`);
  document.documentElement.dataset.appFont = selected;
}
