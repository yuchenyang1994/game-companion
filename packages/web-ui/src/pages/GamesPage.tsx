import { FormEvent, useState } from "react";
import { BookOpen, Check, Gamepad2, Plus, Trash2 } from "lucide-react";
import { useCompanionStore } from "@game-companion/shared-client";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";

export function GamesPage() {
  const { state, switchGame, createGame, deleteGame } = useCompanionStore();
  const [dialogOpen, setDialogOpen] = useState(false);
  const [newGameId, setNewGameId] = useState("");
  const [newGameNotes, setNewGameNotes] = useState("");
  const [submitting, setSubmitting] = useState(false);

  const games = state?.games ?? [];
  const activeId = state?.active_game.id ?? "default";

  const handleCreate = async (e: FormEvent) => {
    e.preventDefault();
    const id = newGameId.trim();
    if (!id) return;
    setSubmitting(true);
    try {
      await createGame(id, newGameNotes.trim());
      setNewGameId("");
      setNewGameNotes("");
      setDialogOpen(false);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mx-auto max-w-4xl space-y-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold tracking-tight">游戏档案与记忆</h2>
            <p className="mt-0.5 text-xs text-muted-foreground">
              每个游戏以不可变 ID 独立持久化对话与 L1/L2 摘要，AI 可根据画面自动生成中文名并切换。
            </p>
          </div>

          <Dialog open={dialogOpen} onOpenChange={setDialogOpen}>
            <DialogTrigger asChild>
              <Button size="default">
                <Plus className="h-3.5 w-3.5" />
                新建游戏档案
              </Button>
            </DialogTrigger>
            <DialogContent>
              <form onSubmit={handleCreate} className="space-y-4">
                <DialogHeader>
                  <DialogTitle>新建游戏档案</DialogTitle>
                  <DialogDescription>
                    只需填写一个简短 ID，游戏显示名可留给 AI 看屏后自动补全。
                  </DialogDescription>
                </DialogHeader>

                <div className="space-y-3">
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-foreground">游戏 ID</label>
                    <Input
                      value={newGameId}
                      onChange={(e) => setNewGameId(e.target.value)}
                      placeholder="例如：elden-ring / zelda-totk / black-myth"
                      autoFocus
                    />
                  </div>
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-foreground">
                      备注与防剧透偏好（可选）
                    </label>
                    <Input
                      value={newGameNotes}
                      onChange={(e) => setNewGameNotes(e.target.value)}
                      placeholder="例如：一周目严禁剧透剧情，可以提示隐藏房间和配装"
                    />
                  </div>
                </div>

                <DialogFooter>
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => setDialogOpen(false)}
                  >
                    取消
                  </Button>
                  <Button type="submit" disabled={!newGameId.trim() || submitting}>
                    {submitting ? "创建中..." : "创建并切换"}
                  </Button>
                </DialogFooter>
              </form>
            </DialogContent>
          </Dialog>
        </div>

        {/* 游戏档案卡片网格 */}
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {games.map((g) => {
            const isActive = g.id === activeId;
            return (
              <Card
                key={g.id}
                className={cn(
                  "flex flex-col justify-between transition-colors",
                  isActive && "border-primary/60 bg-primary/[0.06]"
                )}
              >
                <CardHeader className="pb-2">
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <CardTitle className="flex items-center gap-1.5 truncate text-sm">
                        <Gamepad2 className="h-3.5 w-3.5 text-primary shrink-0" />
                        <span className="truncate">{g.display_name || g.id}</span>
                      </CardTitle>
                      <CardDescription className="mt-1 font-mono text-[11px]">
                        {g.id}
                      </CardDescription>
                    </div>
                    {isActive && <Badge variant="default">当前</Badge>}
                  </div>
                </CardHeader>
                <CardContent className="space-y-3">
                  <p className="line-clamp-2 min-h-[2rem] text-[11px] leading-relaxed text-muted-foreground">
                    {g.notes || "暂无备注或防剧透设定"}
                  </p>
                  <div className="flex items-center justify-between gap-2 pt-1">
                    <span className="text-[10px] text-muted-foreground">
                      {new Date(g.last_played_at).toLocaleDateString()}
                    </span>
                    <div className="flex items-center gap-1.5">
                      {!isActive && (
                        <Button
                          size="sm"
                          variant="outline"
                          onClick={() => switchGame(g.id)}
                        >
                          <Check className="h-3 w-3" />
                          切换
                        </Button>
                      )}
                      {g.id !== "default" && (
                        <Button
                          size="icon"
                          variant="ghost"
                          className="h-7 w-7 text-muted-foreground hover:text-rose-300"
                          title="删除该游戏档案"
                          onClick={() => deleteGame(g.id)}
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      )}
                    </div>
                  </div>
                </CardContent>
              </Card>
            );
          })}
        </div>

        {/* 当前游戏记忆详情 */}
        <Card>
          <CardHeader>
            <div className="flex items-center justify-between">
              <div>
                <CardTitle className="flex items-center gap-1.5">
                  <BookOpen className="h-4 w-4 text-primary" />
                  当前游戏记忆：{state?.active_game.display_name || activeId}
                </CardTitle>
                <CardDescription className="mt-1">
                  采用日志式三层逐层压缩（L0 原始日志 → L1 段落摘要 → L2 游戏滚动总览），无需向量库。
                </CardDescription>
              </div>
              <Badge variant="outline" className="font-mono">
                Tokens {state?.session_input_tokens ?? 0} / {state?.session_output_tokens ?? 0}
              </Badge>
            </div>
          </CardHeader>
          <CardContent className="space-y-4">
            <div className="space-y-1.5">
              <div className="text-xs font-medium text-indigo-300">L2 游戏滚动总览</div>
              <div className="rounded-lg border border-border bg-background/70 p-3 text-xs leading-relaxed text-zinc-200 whitespace-pre-wrap">
                {state?.game_overview || "尚未生成 L2 总览（累积多条 L1 摘要后自动向上合并）。"}
              </div>
            </div>

            <div className="space-y-2">
              <div className="text-xs font-medium text-muted-foreground">
                L1 段落摘要（{state?.recent_summaries.length ?? 0} 条）
              </div>
              {(state?.recent_summaries ?? []).length === 0 ? (
                <div className="rounded-lg border border-dashed border-border p-4 text-center text-xs text-muted-foreground">
                  当前游戏还没有 L1 压缩摘要。
                </div>
              ) : (
                <div className="space-y-2">
                  {state?.recent_summaries.map((sum) => (
                    <div
                      key={sum.id}
                      className="rounded-lg border border-border bg-background/60 p-3 text-xs leading-relaxed text-zinc-300"
                    >
                      <div className="mb-1 flex items-center justify-between text-[10px] text-muted-foreground">
                        <span>压缩自 {sum.source_count} 条原始消息</span>
                        <span>{new Date(sum.created_at).toLocaleString()}</span>
                      </div>
                      <p className="whitespace-pre-wrap">{sum.content}</p>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </CardContent>
        </Card>
      </div>
    </div>
  );
}
