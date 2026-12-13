import type { ReactNode } from 'react';

import Flash from '@/components/Flash';
import PanelChrome from '@/components/PanelChrome';
import PanelName from '@/components/PanelName';

export default function AuthLayout({
    title,
    subtitle,
    children,
}: {
    title: string;
    subtitle?: string;
    children: ReactNode;
}) {
    return (
        <div className="flex min-h-screen items-center justify-center px-4">
            <PanelChrome title={title} />
            <div className="w-full max-w-sm space-y-6">
                <div className="space-y-1 text-center">
                    <div className="text-lg font-semibold tracking-tight">
                        <PanelName />
                    </div>
                    <h1 className="text-2xl font-semibold">{title}</h1>
                    {subtitle && <p className="text-sm text-fg-muted">{subtitle}</p>}
                </div>
                <Flash />
                <div className="card space-y-4">{children}</div>
            </div>
        </div>
    );
}
