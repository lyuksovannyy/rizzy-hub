import '@xterm/xterm/css/xterm.css';

import { FitAddon } from '@xterm/addon-fit';
import { Terminal } from '@xterm/xterm';
import { useEffect, useRef } from 'react';

import { appearanceEvent } from '@/lib/appearance';
import { tokenColor } from '@/lib/tokenColor';

export type TerminalState = 'connecting' | 'open' | 'closed';

/** The panel's own colours, so a terminal looks like the logs around it in both themes. */
function themeOf() {
    const background = tokenColor('--panel', '--code-bg');
    return {
        background,
        foreground: tokenColor('--fg'),
        cursor: tokenColor('--accent-ink'),
        cursorAccent: background,
        selectionBackground: `${tokenColor('--accent')}59`,
    };
}

/**
 * A terminal over one of the hub's sockets: bytes both ways, sizes as JSON. A new `attempt`
 * connects again.
 */
export default function WebTerminal({
    socket: path,
    label,
    attempt,
    onState,
}: {
    socket: string;
    label: string;
    attempt: number;
    onState: (state: TerminalState) => void;
}) {
    const element = useRef<HTMLDivElement>(null);
    const report = useRef(onState);
    report.current = onState;

    useEffect(() => {
        if (!element.current) return;

        const term = new Terminal({
            cursorBlink: !matchMedia('(prefers-reduced-motion: reduce)').matches,
            fontFamily: getComputedStyle(element.current).fontFamily,
            fontSize: 13,
            theme: themeOf(),
            // Programs pick their colours for a black screen; on a light one they are darkened to be read.
            minimumContrastRatio: 4.5,
        });
        const fit = new FitAddon();
        term.loadAddon(fit);
        term.open(element.current);
        term.textarea?.setAttribute('aria-label', label);
        fit.fit();
        term.focus();

        const scheme = window.location.protocol === 'https:' ? 'wss' : 'ws';
        const socket = new WebSocket(`${scheme}://${window.location.host}${path}?rows=${term.rows}&cols=${term.cols}`);
        socket.binaryType = 'arraybuffer';
        const encoder = new TextEncoder();
        let gone = false;

        report.current('connecting');
        socket.onopen = () => report.current('open');
        socket.onclose = () => !gone && report.current('closed');
        socket.onmessage = (event) =>
            term.write(typeof event.data === 'string' ? event.data : new Uint8Array(event.data as ArrayBuffer));

        const input = term.onData((data) => socket.readyState === WebSocket.OPEN && socket.send(encoder.encode(data)));
        const resize = term.onResize(
            ({ rows, cols }) => socket.readyState === WebSocket.OPEN && socket.send(JSON.stringify({ rows, cols })),
        );
        const observer = new ResizeObserver(() => fit.fit());
        observer.observe(element.current);
        const retheme = () => (term.options.theme = themeOf());
        window.addEventListener(appearanceEvent, retheme);

        return () => {
            gone = true;
            observer.disconnect();
            window.removeEventListener(appearanceEvent, retheme);
            input.dispose();
            resize.dispose();
            socket.close();
            term.dispose();
        };
    }, [path, label, attempt]);

    return (
        // Two layers, as in `themeOf`: the terminal can't be see-through, so nothing behind it may show beside it.
        <div className="overflow-hidden rounded-lg border border-line bg-panel">
            <div className="bg-code p-2">
                <div ref={element} className="h-[70vh] overflow-hidden font-mono" />
            </div>
        </div>
    );
}
