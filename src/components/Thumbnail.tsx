import { memo, useEffect, useRef, useState } from "react";
import { thumbnailSrc } from "../lib/api";

type Job = { id: string; repair: boolean; finish: (src: string | null) => void };
const waiting = new Set<Job>();
let active = false;

async function processQueue() {
  if (active) return;
  active = true;
  try {
    for (const job of waiting) {
      waiting.delete(job);
      try {
        job.finish(await thumbnailSrc(job.id, job.repair));
      } catch {
        job.finish(null);
      }
    }
  } finally {
    active = false;
  }
}

export default memo(function Thumbnail({ id, alt, lazy = false }: { id: string; alt: string; lazy?: boolean }) {
  const [src, setSrc] = useState<string | null>();
  const [repair, setRepair] = useState(false);
  const [visible, setVisible] = useState(!lazy);
  const placeholder = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (visible || !placeholder.current) return;
    const observer = new IntersectionObserver(entries => {
      if (entries.some(entry => entry.isIntersecting)) setVisible(true);
    }, { rootMargin: "160px" });
    observer.observe(placeholder.current);
    return () => observer.disconnect();
  }, [visible]);

  useEffect(() => {
    if (!visible) return;
    let mounted = true;
    const job: Job = {
      id, repair, finish: value => {
        if (mounted) setSrc(value);
      },
    };
    waiting.add(job);
    void processQueue();
    return () => {
      mounted = false;
      waiting.delete(job);
    };
  }, [id, repair, visible]);

  return src ? (
    <img className="thumbnail" src={src} alt={alt} decoding="async"
      onError={() => { setSrc(repair ? null : undefined); if (!repair) setRepair(true); }} />
  ) : (
    <div ref={placeholder} className="thumbnail thumbnail-placeholder" role="img"
      aria-label={src === null ? "Preview unavailable" : `Loading ${alt || "wallpaper"}`}>
      {src === null && "Preview unavailable"}
    </div>
  );
});
