import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { formatAge } from "@/panels/bazaar/format";
import { api } from "@/services/api";
import { prepareArticleHtml } from "./sanitizeArticleHtml";
import { extractInternalWikiTitle } from "./wikiLinks";

import "./wikiArticle.css";

interface WikiArticleViewProps {
  source: string;
  title: string;
  onNavigate: (source: string, title: string) => void;
}

export function WikiArticleView({ source, title, onNavigate }: WikiArticleViewProps) {
  const { data: article, isLoading } = useQuery({
    queryKey: ["wiki-article", source, title],
    queryFn: () => api.getWikiArticle(source, title),
  });

  const sanitizedHtml = useMemo(
    () => (article ? prepareArticleHtml(article.html, source) : ""),
    [article, source],
  );

  function handleClick(e: React.MouseEvent<HTMLDivElement>) {
    const anchor = (e.target as HTMLElement).closest("a");
    if (!anchor) return;
    const href = anchor.getAttribute("href");
    if (!href || href.startsWith("#")) return; // in-page anchor -- let it scroll natively

    e.preventDefault();
    const internalTitle = extractInternalWikiTitle(href);
    if (internalTitle) {
      onNavigate(source, internalTitle);
      return;
    }

    let absoluteUrl = href;
    try {
      absoluteUrl = new URL(href, article?.url).toString();
    } catch {
      // Leave href as-is; openUrl will reject an unusable string harmlessly.
    }
    void openUrl(absoluteUrl).catch(() => {});
  }

  if (isLoading) {
    return <div className="p-3 text-xs text-muted-foreground">Loading...</div>;
  }

  if (!article) {
    return (
      <div className="p-3 text-xs text-muted-foreground">
        No article found for &quot;{title}&quot; on this wiki.
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-2 border-b px-2 py-1.5">
        <span className="truncate text-sm font-medium">{article.title}</span>
        <Badge variant="outline" className="shrink-0 font-normal text-muted-foreground">
          {article.source_label}
        </Badge>
        <Badge
          variant="outline"
          className="shrink-0 font-normal text-muted-foreground"
          title="How long ago sbc cached this article"
        >
          cached {formatAge(article.data_age_seconds)}
        </Badge>
        {article.source_date != null && (
          <Badge
            variant="outline"
            className="shrink-0 font-normal text-muted-foreground"
            title="When this article was last edited on the wiki"
          >
            edited {formatAge(Math.max(0, Date.now() / 1000 - article.source_date))}
          </Badge>
        )}
        <Button
          variant="ghost"
          size="icon-sm"
          className="ml-auto"
          onClick={() => void openUrl(article.url)}
          aria-label="Open in browser"
        >
          <ExternalLink className="size-3.5" />
        </Button>
      </div>
      <ScrollArea className="min-h-0 flex-1">
        <div
          className="wiki-article p-3 text-sm"
          onClick={handleClick}
          // Sanitized via DOMPurify in prepareArticleHtml -- see
          // sanitizeArticleHtml.ts. Never render `article.html` directly.
          dangerouslySetInnerHTML={{ __html: sanitizedHtml }}
        />
      </ScrollArea>
    </div>
  );
}
