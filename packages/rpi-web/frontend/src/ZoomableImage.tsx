import { useCallback, useContext, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { X } from "lucide-react";
import { translate, type Language } from "./i18n";
import { ProjectImageContext, projectImageSource } from "./projectImages";

type Transform = { x: number; y: number; scale: number };

const IDENTITY: Transform = { x: 0, y: 0, scale: 1 };
const MIN_SCALE = 0.5;
const MAX_SCALE = 8;

function clamp(value: number, min: number, max: number) {
  return Math.min(max, Math.max(min, value));
}

function isIdentity(transform: Transform) {
  return transform.x === 0 && transform.y === 0 && transform.scale === 1;
}

function ImageViewer({
  src,
  alt,
  language,
  onClose,
}: {
  src: string;
  alt: string;
  language: Language;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const viewportRef = useRef<HTMLDivElement>(null);
  const imageRef = useRef<HTMLImageElement>(null);
  const [transform, setTransform] = useState<Transform>(IDENTITY);
  const transformRef = useRef(transform);
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const gesture = useRef<{ distance: number; scale: number } | null>(null);
  const dragging = useRef(false);
  const reset = () => {
    transformRef.current = IDENTITY;
    setTransform(IDENTITY);
  };
  const updateTransform = useCallback((nextTransform: Transform) => {
    const viewport = viewportRef.current;
    const image = imageRef.current;
    let limitX = 0;
    let limitY = 0;
    if (viewport && image) {
      const box = viewport.getBoundingClientRect();
      limitX = Math.max(
        0,
        (image.offsetWidth * nextTransform.scale - box.width) / 2,
      );
      limitY = Math.max(
        0,
        (image.offsetHeight * nextTransform.scale - box.height) / 2,
      );
    }
    const bounded: Transform = {
      ...nextTransform,
      x: clamp(nextTransform.x, -limitX, limitX),
      y: clamp(nextTransform.y, -limitY, limitY),
    };
    const current = transformRef.current;
    if (
      bounded.x === current.x &&
      bounded.y === current.y &&
      bounded.scale === current.scale
    )
      return;
    transformRef.current = bounded;
    setTransform(bounded);
  }, []);

  useEffect(() => {
    const viewport = viewportRef.current;
    const image = imageRef.current;
    if (!viewport || !image) return;
    const observer = new ResizeObserver(() =>
      updateTransform(transformRef.current),
    );
    observer.observe(viewport);
    observer.observe(image);
    return () => observer.disconnect();
  }, [updateTransform]);

  useEffect(() => {
    const dialog = ref.current!;
    const previousFocus = document.activeElement;
    const overflow = document.body.style.overflow;
    dialog.showModal();
    document.body.style.overflow = "hidden";
    // Wheel and touch gestures inside the viewer must never change the page.
    const preventPageZoom = (event: WheelEvent) => {
      // The wheel must zoom the viewer image, never the document itself. Firefox
      // maps Ctrl+wheel to full-page zoom and does not honor a passive listener.
      if (
        event.ctrlKey ||
        event.metaKey ||
        event.target !== event.currentTarget
      )
        event.preventDefault();
    };
    document.addEventListener("wheel", preventPageZoom, { passive: false });
    const preventGestureZoom = (event: Event) => event.preventDefault();
    document.addEventListener("gesturestart", preventGestureZoom);
    document.addEventListener("gesturechange", preventGestureZoom);
    closeButton.current?.focus({ preventScroll: true });
    return () => {
      dialog.close();
      document.body.style.overflow = overflow;
      document.removeEventListener("wheel", preventPageZoom);
      document.removeEventListener("gesturestart", preventGestureZoom);
      document.removeEventListener("gesturechange", preventGestureZoom);
      if (previousFocus instanceof HTMLElement && previousFocus.isConnected)
        previousFocus.focus({ preventScroll: true });
    };
  }, []);

  return createPortal(
    <dialog
      ref={ref}
      className="image-viewer"
      aria-label={translate(language, "imageViewer")}
      onCancel={(event) => {
        event.preventDefault();
        // This viewer can be portalled from another dialog (file preview).
        // Closing the top layer must not cancel that underlying dialog too.
        event.stopPropagation();
        onClose();
      }}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape") event.stopPropagation();
        if (event.key !== "Tab") return;
        const buttons = event.currentTarget.querySelectorAll<HTMLButtonElement>(
          "button:not(:disabled)",
        );
        const first = buttons[0];
        const last = buttons[buttons.length - 1];
        if (event.shiftKey && document.activeElement === first) {
          event.preventDefault();
          last?.focus();
        } else if (!event.shiftKey && document.activeElement === last) {
          event.preventDefault();
          first?.focus();
        }
      }}
    >
      <div className="image-viewer-content">
        <header className="image-viewer-toolbar">
          <h2>{alt || translate(language, "imageViewer")}</h2>
          {!isIdentity(transform) && (
            <button
              type="button"
              onClick={(event) => {
                reset();
                event.currentTarget.blur();
              }}
            >
              {translate(language, "imageReset")}
            </button>
          )}
          <button
            ref={closeButton}
            type="button"
            className="icon-button"
            aria-label={translate(language, "closeDialog")}
            title={translate(language, "closeDialog")}
            onClick={onClose}
          >
            <X size={20} />
          </button>
        </header>
        <div
          ref={viewportRef}
          className="image-viewer-viewport"
          data-modifiable={!isIdentity(transform)}
          onWheel={(event) => {
            event.preventDefault();
            const current = transformRef.current;
            const nextScale = clamp(
              current.scale * Math.exp(-event.deltaY / 300),
              MIN_SCALE,
              MAX_SCALE,
            );
            if (nextScale === current.scale) return;
            const box = event.currentTarget.getBoundingClientRect();
            const originX = event.clientX - box.left - box.width / 2;
            const originY = event.clientY - box.top - box.height / 2;
            const ratio = nextScale / current.scale;
            updateTransform({
              scale: nextScale,
              x: originX - (originX - current.x) * ratio,
              y: originY - (originY - current.y) * ratio,
            });
          }}
          onPointerDown={(event) => {
            event.currentTarget.setPointerCapture(event.pointerId);
            pointers.current.set(event.pointerId, {
              x: event.clientX,
              y: event.clientY,
            });
            gesture.current = null;
          }}
          onPointerMove={(event) => {
            const points = pointers.current;
            const previous = points.get(event.pointerId);
            if (!previous) return;
            const next = { x: event.clientX, y: event.clientY };
            points.set(event.pointerId, next);
            if (points.size === 1) dragging.current = true;
            if (points.size >= 2) {
              const [first, second] = [...points.values()];
              const distance = Math.hypot(
                second.x - first.x,
                second.y - first.y,
              );
              if (!gesture.current) {
                gesture.current = {
                  distance,
                  scale: transformRef.current.scale,
                };
                return;
              }
              const current = transformRef.current;
              const nextScale = clamp(
                (gesture.current.scale * distance) / gesture.current.distance,
                MIN_SCALE,
                MAX_SCALE,
              );
              updateTransform({ ...current, scale: nextScale });
              return;
            }
            const current = transformRef.current;
            if (isIdentity(current)) return;
            updateTransform({
              ...current,
              x: current.x + (next.x - previous.x),
              y: current.y + (next.y - previous.y),
            });
          }}
          onPointerUp={(event) => {
            dragging.current = false;
            const points = pointers.current;
            points.delete(event.pointerId);
            if (event.currentTarget.hasPointerCapture(event.pointerId))
              event.currentTarget.releasePointerCapture(event.pointerId);
            gesture.current = null;
          }}
          onPointerCancel={(event) => {
            dragging.current = false;
            pointers.current.delete(event.pointerId);
            gesture.current = null;
          }}
        >
          <img
            ref={imageRef}
            src={src}
            alt={alt}
            draggable={false}
            style={{
              transform: `translate3d(${transform.x}px, ${transform.y}px, 0) scale(${transform.scale})`,
            }}
            onLoad={() => updateTransform(transformRef.current)}
            onPointerDown={(event) => {
              if (!dragging.current && event.pointerType === "mouse")
                event.preventDefault();
            }}
          />
        </div>
      </div>
    </dialog>,
    document.body,
  );
}

/** Reuse the already validated image source; never proxy or navigate to it. */
export function ZoomableImage({
  src: rawSource,
  alt = "",
  title,
  language,
  onError,
}: {
  src?: string;
  alt?: string;
  title?: string;
  language: Language;
  onError?: () => void;
}) {
  const project = useContext(ProjectImageContext);
  const src = rawSource ? projectImageSource(rawSource, project) : undefined;
  const [expanded, setExpanded] = useState<string | null>(null);
  const open = (image: HTMLImageElement) => {
    image.focus({ preventScroll: true });
    setExpanded(image.currentSrc || src || null);
  };
  return (
    <>
      <img
        src={src || undefined}
        alt={alt}
        title={title ?? (src ? translate(language, "enlargeImage") : undefined)}
        loading="lazy"
        onError={onError}
        className={src ? "zoomable-image" : undefined}
        role={src ? "button" : undefined}
        tabIndex={src ? 0 : undefined}
        aria-label={
          src
            ? `${translate(language, "enlargeImage")}${alt ? `: ${alt}` : ""}`
            : undefined
        }
        onClick={(event) => {
          if (!src) return;
          event.preventDefault();
          event.stopPropagation();
          open(event.currentTarget);
        }}
        onKeyDown={(event) => {
          if (!src || (event.key !== "Enter" && event.key !== " ")) return;
          event.preventDefault();
          event.stopPropagation();
          open(event.currentTarget);
        }}
      />
      {expanded && (
        <ImageViewer
          src={expanded}
          alt={alt}
          language={language}
          onClose={() => setExpanded(null)}
        />
      )}
    </>
  );
}
