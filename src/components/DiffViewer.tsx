import { useEffect, useRef, useState } from "react";
import { Check, Copy, FileCode2, FileMinus2, FilePlus2, WrapText } from "lucide-react";
import { Badge, Button, SegmentedControl } from "@/components/ui";
import { useI18n } from "@/stores/appStore";
import { cn, copyToClipboard } from "@/lib/utils";
import type { DiffLine, FileDiff } from "@/types/models";

interface SplitRow {
  left: DiffLine | null;
  right: DiffLine | null;
  isHunk?: boolean;
  hunkText?: string;
}

function buildSplitRows(lines: DiffLine[]): SplitRow[] {
  const rows: SplitRow[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (line.kind === "hunk") {
      rows.push({ left: null, right: null, isHunk: true, hunkText: line.content });
      i++;
      continue;
    }
    if (line.kind === "context") {
      rows.push({ left: line, right: line });
      i++;
      continue;
    }
    const removes: DiffLine[] = [];
    const adds: DiffLine[] = [];
    while (i < lines.length && lines[i].kind === "remove") {
      removes.push(lines[i++]);
    }
    while (i < lines.length && lines[i].kind === "add") {
      adds.push(lines[i++]);
    }
    const max = Math.max(removes.length, adds.length);
    for (let k = 0; k < max; k++) {
      rows.push({ left: removes[k] ?? null, right: adds[k] ?? null });
    }
  }
  return rows;
}

export function DiffViewer({
  files,
  defaultMode = "unified",
}: {
  files: FileDiff[];
  defaultMode?: "unified" | "split";
}) {
  const { zh, t } = useI18n();
  const [mode, setMode] = useState<"unified" | "split">(defaultMode);
  const [wrapSplit, setWrapSplit] = useState(true);
  const [copiedPath, setCopiedPath] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const changed = files.filter((f) => f.changeKind !== "unchanged");

  if (changed.length === 0) {
    return (
      <div className="rounded-lg border border-dashed border-border bg-muted/25 px-5 py-8 text-center text-[12.5px] text-muted-foreground">
        {t.config.noPending}
      </div>
    );
  }

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-[12px] text-muted-foreground">
          {changed.length} {t.config.snapshotFiles} ·{" "}
          <span className="font-mono text-emerald-600 dark:text-emerald-400">
            +{changed.reduce((s, f) => s + f.additions, 0)}
          </span>{" "}
          <span className="font-mono text-red-600 dark:text-red-400">
            -{changed.reduce((s, f) => s + f.deletions, 0)}
          </span>
        </div>
        <div className="flex items-center gap-2">
          {mode === "split" && (
            <Button
              variant={wrapSplit ? "secondary" : "outline"}
              size="xs"
              onClick={() => setWrapSplit((v) => !v)}
              title={
                wrapSplit
                  ? zh
                    ? "当前自动折行，点击切换为横向滚动"
                    : "Line wrap enabled — click for horizontal scroll"
                  : zh
                    ? "当前横向滚动，点击开启自动折行"
                    : "Horizontal scroll — click to wrap long lines"
              }
            >
              <WrapText className="h-3 w-3" />
              <span>{wrapSplit ? (zh ? "折行" : "Wrap") : zh ? "横向滚动" : "Scroll"}</span>
            </Button>
          )}
          <SegmentedControl
            size="sm"
            value={mode}
            onChange={setMode}
            options={[
              { value: "unified", label: t.config.unified },
              { value: "split", label: t.config.split },
            ]}
          />
        </div>
      </div>

      {changed.map((file) => {
        const icon =
          file.changeKind === "create" ? (
            <FilePlus2 className="h-3.5 w-3.5 text-emerald-500" />
          ) : file.changeKind === "delete" ? (
            <FileMinus2 className="h-3.5 w-3.5 text-red-500" />
          ) : (
            <FileCode2 className="h-3.5 w-3.5 text-blue-500" />
          );

        const kindBadge =
          file.changeKind === "create" ? (
            <Badge variant="success">{t.config.create}</Badge>
          ) : file.changeKind === "delete" ? (
            <Badge variant="destructive">{t.config.delete}</Badge>
          ) : (
            <Badge variant="info">{t.config.modify}</Badge>
          );

        return (
          <div
            key={file.path}
            className="rounded-lg border border-border bg-card"
          >
            <div className="sticky top-0 z-10 flex items-center justify-between gap-2 rounded-t-[7px] border-b border-border bg-card/95 backdrop-blur-sm px-3 py-2">
              <div className="flex items-center gap-2 min-w-0">
                {icon}
                <span className="truncate font-mono text-[12px] font-medium text-foreground">
                  {file.displayPath}
                </span>
                {kindBadge}
              </div>
              <div className="flex items-center gap-2 shrink-0">
                <span className="font-mono text-[11px] text-emerald-600 dark:text-emerald-400">
                  +{file.additions}
                </span>
                <span className="font-mono text-[11px] text-red-600 dark:text-red-400">
                  -{file.deletions}
                </span>
                <Button
                  variant="ghost"
                  size="xs"
                  aria-label={zh ? "复制 Diff" : "Copy diff"}
                  title={zh ? "复制 Diff" : "Copy diff"}
                  onClick={async () => {
                    const ok = await copyToClipboard(file.unified);
                    if (!ok) return;
                    const target = file.path;
                    setCopiedPath(target);
                    if (copyTimerRef.current !== null) {
                      window.clearTimeout(copyTimerRef.current);
                    }
                    copyTimerRef.current = window.setTimeout(() => {
                      copyTimerRef.current = null;
                      setCopiedPath((curr) => (curr === target ? null : curr));
                    }, 1500);
                  }}
                >
                  {copiedPath === file.path ? (
                    <Check className="h-3 w-3 text-emerald-500" />
                  ) : (
                    <Copy className="h-3 w-3" />
                  )}
                </Button>
              </div>
            </div>

            {mode === "unified" ? (
              <div className="table-scroll-x overflow-x-auto rounded-b-[7px] font-mono text-[11.5px] leading-[1.6]">
                <table className="w-full border-collapse">
                  <tbody>
                    {file.lines.map((line, idx) => (
                      <tr
                        key={idx}
                        className={cn(
                          line.kind === "add" && "bg-emerald-500/12 text-emerald-950 dark:text-emerald-200",
                          line.kind === "remove" && "bg-red-500/12 text-red-950 dark:text-red-200",
                          line.kind === "hunk" && "bg-blue-500/8 text-blue-600 dark:text-blue-400",
                        )}
                      >
                        <td className="w-9 select-none border-r border-border/50 px-2 text-right text-[10.5px] text-muted-foreground/65">
                          {line.oldLine ?? ""}
                        </td>
                        <td className="w-9 select-none border-r border-border/50 px-2 text-right text-[10.5px] text-muted-foreground/65">
                          {line.newLine ?? ""}
                        </td>
                        <td className="w-5 select-none pl-2 text-center font-semibold opacity-75">
                          {line.kind === "add"
                            ? "+"
                            : line.kind === "remove"
                              ? "-"
                              : line.kind === "hunk"
                                ? ""
                                : " "}
                        </td>
                        <td className="whitespace-pre pr-3">{line.content}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <div className="table-scroll-x overflow-x-auto rounded-b-[7px] font-mono text-[11.5px] leading-[1.6]">
                <table
                  className={cn(
                    "w-full border-collapse",
                    wrapSplit ? "min-w-[560px] table-fixed" : "min-w-[760px]",
                  )}
                >
                  <colgroup>
                    <col className="w-9" />
                    <col className={wrapSplit ? "w-[calc(50%-36px)]" : undefined} />
                    <col className="w-9" />
                    <col className={wrapSplit ? "w-[calc(50%-36px)]" : undefined} />
                  </colgroup>
                  <tbody>
                    {buildSplitRows(file.lines).map((row, idx) =>
                      row.isHunk ? (
                        <tr
                          key={idx}
                          className="bg-blue-500/8 text-blue-600 dark:text-blue-400"
                        >
                          <td colSpan={4} className="px-3 py-0.5 text-[11px]">
                            {row.hunkText}
                          </td>
                        </tr>
                      ) : (
                        <tr key={idx} className="border-b border-border/20 last:border-b-0 align-top">
                          <td className="select-none border-r border-border/40 px-1.5 text-right text-[10px] text-muted-foreground/60">
                            {row.left?.oldLine ?? ""}
                          </td>
                          <td
                            title={row.left?.content}
                            className={cn(
                              "border-r border-border px-2",
                              wrapSplit ? "whitespace-pre-wrap break-all" : "whitespace-pre",
                              row.left?.kind === "remove" &&
                                "bg-red-500/12 text-red-950 dark:text-red-200",
                              !row.left && "bg-muted/30",
                            )}
                          >
                            {row.left?.content ?? ""}
                          </td>
                          <td className="select-none border-r border-border/40 px-1.5 text-right text-[10px] text-muted-foreground/60">
                            {row.right?.newLine ?? ""}
                          </td>
                          <td
                            title={row.right?.content}
                            className={cn(
                              "px-2",
                              wrapSplit ? "whitespace-pre-wrap break-all" : "whitespace-pre",
                              row.right?.kind === "add" &&
                                "bg-emerald-500/12 text-emerald-950 dark:text-emerald-200",
                              !row.right && "bg-muted/30",
                            )}
                          >
                            {row.right?.content ?? ""}
                          </td>
                        </tr>
                      ),
                    )}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
