import { Head, usePage } from '@inertiajs/react';
import { useEffect } from 'react';

import { applyAppearance, onSystemThemeChange } from '@/lib/appearance';
import type { SharedProps } from '@/types';

// Pages mount their own layout; fade the background in once, not on every visit.
let shownBackground: string | undefined;

/**
 * The saved appearance for every layout: tokens on <html>, title, favicon, and the optional
 * background. A video background stays paused for people who ask for reduced motion.
 */
export default function PanelChrome({ title }: { title?: string }) {
    const { appearance, appName } = usePage<SharedProps>().props;
    const panelName = appearance.panelName ?? appName;

    useEffect(() => {
        applyAppearance(appearance);
        return appearance.theme === 'system' ? onSystemThemeChange(() => applyAppearance(appearance)) : undefined;
    }, [appearance]);

    // The first paint's <link rel="icon"> comes from app.html; keep that one element current.
    useEffect(() => {
        let link = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
        if (!appearance.favicon) {
            link?.remove();
            return;
        }
        if (!link) {
            link = document.createElement('link');
            link.rel = 'icon';
            document.head.append(link);
        }
        link.href = appearance.favicon;
    }, [appearance.favicon]);

    const background = appearance.background;
    const fadeIn = background !== null && background.url !== shownBackground;

    useEffect(() => {
        shownBackground = background?.url;
    }, [background?.url]);
    const reducedMotion = typeof window !== 'undefined' && matchMedia('(prefers-reduced-motion: reduce)').matches;

    return (
        <>
            <Head>
                <title>{title ? `${title} · ${panelName}` : panelName}</title>
            </Head>
            {background && (
                <div aria-hidden className={`pointer-events-none fixed inset-0 -z-10 ${fadeIn ? 'animate-fade' : ''}`}>
                    {background.kind === 'video' ? (
                        <video
                            src={background.url}
                            className="h-full w-full object-cover"
                            autoPlay={!reducedMotion}
                            muted
                            loop
                            playsInline
                        />
                    ) : (
                        <img src={background.url} alt="" className="h-full w-full object-cover" />
                    )}
                    <div
                        className="absolute inset-0 bg-bg"
                        style={{ opacity: `var(--bg-dim, ${background.dim / 100})` }}
                    />
                </div>
            )}
        </>
    );
}
