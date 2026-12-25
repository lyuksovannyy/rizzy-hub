import '@xterm/xterm/css/xterm.css';

import { FitAddon } from '@xterm/addon-fit';
import { Terminal } from '@xterm/xterm';
import { useEffect, useRef, useState } from 'react';

import Button from '@/components/ui/Button';
import PageHeader from '@/components/ui/PageHeader';
import { statusLabel } from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import type { Server } from '@/types';

type Status = 'connecting' | 'open' | 'closed';

export default function ServerTerminal({ server, tmuxMissing }: { server: Server; tmuxMissing: boolean }) {
    const element = useRef<HTMLDivElement>(null);
    const [status, setStatus] = useState<Status>('connecting');
    const [attempt, setAttempt] = useState(0);

    useEffect(() => {
        if (!element.current) return;

        const term = new Terminal({
            cursorBlink: true,
            fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
            fontSize: 13,
            theme: { background: '#000000' },
        });
        const fit = new FitAddon();
        term.loadAddon(fit);
        term.open(element.current);
        fit.fit();
        term.focus();

        const scheme = window.location.protocol === 'https:' ? 'wss' : 'ws';
        const socket = new WebSocket(
            `${scheme}://${window.location.host}/servers/${server.uuid}/terminal/socket?rows=${term.rows}&cols=${term.cols}`,
        );
        socket.binaryType = 'arraybuffer';
        const encoder = new TextEncoder();

        setStatus('connecting');
        socket.onopen = () => setStatus('open');
        socket.onclose = () => setStatus('closed');
        socket.onmessage = (event) =>
            term.write(typeof event.data === 'string' ? event.data : new Uint8Array(event.data as ArrayBuffer));

        const input = term.onData((data) => socket.readyState === WebSocket.OPEN && socket.send(encoder.encode(data)));
        const resize = term.onResize(
            ({ rows, cols }) => socket.readyState === WebSocket.OPEN && socket.send(JSON.stringify({ rows, cols })),
        );
        const observer = new ResizeObserver(() => fit.fit());
        observer.observe(element.current);

        return () => {
            observer.disconnect();
            input.dispose();
            resize.dispose();
            socket.close();
            term.dispose();
        };
    }, [server.uuid, attempt]);

    return (
        <AppLayout
            title={`${server.name} terminal`}
            crumbs={[{ label: server.name, href: `/servers/${server.uuid}` }, { label: 'Terminal' }]}
        >
            <PageHeader
                icon="code"
                title="Terminal"
                description={
                    <>
                        <span className="font-mono">
                            {server.username}@{server.host}
                        </span>
                        ,{' '}
                        <span role="status">
                            {status !== 'open'
                                ? statusLabel(status)
                                : tmuxMissing
                                  ? 'Connected'
                                  : 'Connected, tmux session "rizzy"'}
                        </span>
                    </>
                }
                actions={
                    status === 'closed' && (
                        <Button type="button" onClick={() => setAttempt((n) => n + 1)}>
                            Reconnect
                        </Button>
                    )
                }
            />
            {tmuxMissing && (
                <p className="max-w-prose text-sm text-warning">
                    tmux isn&apos;t installed on this server, so the shell ends when you close this tab. Check server on
                    the server page shows the command that installs it.
                </p>
            )}
            <div className="rounded-2xl border border-line bg-black p-2">
                <div ref={element} className="h-[75vh] overflow-hidden" />
            </div>
        </AppLayout>
    );
}
