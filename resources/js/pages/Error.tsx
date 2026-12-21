import { Link } from '@inertiajs/react';

import Icon from '@/components/ui/Icon';

interface Props {
    error: {
        status: number;
        message: string;
    };
}

const explanations: Record<number, string> = {
    403: 'Full access is locked, or this action is not allowed. Unlock it from the Locked button and try again.',
    404: 'This page does not exist, or what it showed was removed.',
    419: 'The page sat open too long. Reload it and try again.',
    429: 'Too many tries in a short time. Wait a minute and try again.',
};

export default function Error({ error }: Props) {
    const explanation =
        explanations[error.status] ?? 'Something went wrong on the hub. The server log has the details.';

    return (
        <div className="flex min-h-screen items-center justify-center bg-bg px-6 text-fg">
            <main className="card w-full max-w-md animate-enter space-y-4 text-center">
                <Icon name="warning" size={28} className="mx-auto text-fg-muted" />
                <div>
                    <p className="text-sm text-fg-subtle">Error {error.status}</p>
                    <h1 className="text-xl font-semibold">{error.message}</h1>
                </div>
                <p className="text-sm text-fg-muted">{explanation}</p>
                <div className="flex justify-center gap-2">
                    <button type="button" className="btn-ghost" onClick={() => window.history.back()}>
                        Go back
                    </button>
                    <Link href="/" className="btn">
                        Go to start
                    </Link>
                </div>
            </main>
        </div>
    );
}
