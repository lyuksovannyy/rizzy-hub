import Button from '@/components/ui/Button';

/** The buttons of a form in a dialog: Cancel, then the action. */
export default function DialogActions({
    onClose,
    processing,
    label,
    busyLabel,
}: {
    onClose: () => void;
    processing: boolean;
    label: string;
    /** The action while it runs, e.g. "Saving…". */
    busyLabel: string;
}) {
    return (
        <div className="flex flex-wrap justify-end gap-2">
            <Button type="button" variant="ghost" onClick={onClose}>
                Cancel
            </Button>
            <Button disabled={processing}>{processing ? busyLabel : label}</Button>
        </div>
    );
}
