import { Form } from '@inertiajs/react';

import ServerFields from '@/components/servers/ServerFields';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';

/** Adds a server; the answer is its page, open on the setup steps. */
export default function AddServerDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Add server"
            description="The hub reaches it over SSH, on the LAN or the internet, and gives it a permanent WireGuard address that apps use instead of the real one."
        >
            <Form action="/servers" method="post" className="space-y-3">
                {({ errors, processing }) => (
                    <>
                        <ServerFields errors={errors} />
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>{processing ? 'Creating its keys…' : 'Add server'}</Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
