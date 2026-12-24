import { Form } from '@inertiajs/react';

import ServerFields from '@/components/servers/ServerFields';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import type { Server } from '@/types';

export default function EditServerDialog({
    server,
    open,
    onClose,
}: {
    server: Server;
    open: boolean;
    onClose: () => void;
}) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Edit connection"
            description={`Replacing the machine? Change the real address. ${server.wg_address ?? 'The WireGuard address'} and the keys stay, so nothing that talks to it changes.`}
        >
            <Form
                action={`/servers/${server.uuid}`}
                method="put"
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-3"
            >
                {({ errors, processing }) => (
                    <>
                        <ServerFields server={server} errors={errors} />
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>{processing ? 'Saving…' : 'Save connection'}</Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
