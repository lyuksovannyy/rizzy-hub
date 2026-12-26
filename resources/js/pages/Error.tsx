import { Link, usePage } from '@inertiajs/react';

import Icon from '@/components/ui/Icon';
import AppLayout from '@/layouts/AppLayout';
import type { SharedProps } from '@/types';

interface Props {
    error: {
        status: number;
        message: string;
    };
}

/** The protocol's own phrases, in the panel's words. A message of the hub's own is shown as it is. */
const titles: Record<string, string> = {
    Forbidden: 'Not allowed',
    'Not Found': 'Page not found',
    'Page Expired': 'This page has expired',
    'Too Many Requests': 'Too many tries',
    'Internal Server Error': 'Something went wrong',
    'Service Unavailable': 'The hub is not available',
};

const explanations: Record<number, string> = {
    403: 'Full access is locked, or this action is not allowed. Unlock it from the Locked button and try again.',
    404: 'This page does not exist, or what it showed was removed.',
    419: 'The page sat open too long. Reload it and try again.',
    429: 'Too many tries in a short time. Wait a minute and try again.',
};

export default function Error({ error }: Props) {
    const explanation = explanations[error.status] ?? 'The hub could not answer this. The server log has the details.';

    const { auth } = usePage<SharedProps>().props;
    const title = titles[error.message] ?? error.message;
    const ways = (
        <div className="flex flex-wrap justify-center gap-2">
            <button type="button" className="btn-ghost" onClick={() => window.history.back()}>
                Go back
            </button>
            <Link href="/" className="btn">
                Go to Home
            </Link>
        </div>
    );
    const message = (
        <div className="card mx-auto w-full max-w-md space-y-4 px-6 py-12 text-center">
            <Icon name="warning" size={28} className="mx-auto text-fg-muted" />
            <div className="space-y-1">
                <h1 className="text-2xl font-semibold tracking-tight">{title}</h1>
                <p className="text-sm text-fg-muted">{explanation}</p>
            </div>
            {ways}
            <p className="text-xs text-fg-muted">Error {error.status}</p>
        </div>
    );

    // Signed in, it stands in the panel like any page, so a stale link doesn't look like leaving it.
    if (auth) return <AppLayout title={title}>{message}</AppLayout>;

    return <main className="flex min-h-screen items-center bg-bg px-6 text-fg">{message}</main>;
}
