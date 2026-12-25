import Button from '@/components/ui/Button';

/** The end of a form in a dialog: why it was refused as a whole, Cancel, then the action. */
export default function DialogActions({
    onClose,
    processing,
    label,
    busyLabel,
    error,
}: {
    onClose: () => void;
    processing: boolean;
    label: string;
    /** The action while it runs, e.g. "Saving…". */
    busyLabel: string;
    /** A reason no single field is to blame for; it may hold a command on a line of its own. */
    error?: string;
}) {
    return (
        <>
            {error && (
                <p role="alert" className="error wrap-anywhere whitespace-pre-line">
                    {error}
                </p>
            )}
            <div className="flex flex-wrap justify-end gap-2">
                <Button type="button" variant="ghost" onClick={onClose}>
                    Cancel
                </Button>
                <Button disabled={processing}>{processing ? busyLabel : label}</Button>
            </div>
        </>
    );
}
