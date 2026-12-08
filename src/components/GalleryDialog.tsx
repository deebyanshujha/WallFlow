import { ReactNode, useLayoutEffect, useRef } from "react";
import { createPortal } from "react-dom";

export default function GalleryDialog({ title, close, children }: {
  title: string;
  close: () => void;
  children: ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);

  return createPortal(<dialog ref={dialog} className="gallery-dialog" aria-labelledby="gallery-dialog-title"
    onCancel={event => { event.preventDefault(); close(); }}>
    <h2 id="gallery-dialog-title">{title}</h2>
    {children}
  </dialog>, document.body);
}
