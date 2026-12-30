import PortFindings from '@/components/services/compose/PortFindings';
import type { ComposeBlocks } from '@/components/services/compose/useComposeBlocks';
import type { ServiceTexts } from '@/components/services/useServiceTexts';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import Reason from '@/components/ui/Reason';
import { saveThenDeploy } from '@/lib/deployDraft';
import type { PortFinding } from '@/types/ports';

/** Asked before a deploy while there is a draft: a deploy runs what is saved. */
export default function DeployDraftDialog({
    open,
    texts,
    blank,
    ports,
    waits,
    onClose,
    onDeploy,
    onRefused,
}: {
    open: boolean;
    texts: ServiceTexts;
    /** Nothing was ever saved, so there is no saved file to deploy. */
    blank: boolean;
    /** What the hub has against the ports of the draft. */
    ports: PortFinding[];
    /** Whether the hub has yet to say so. */
    waits: ComposeBlocks['waits'];
    onClose: () => void;
    onDeploy: () => void;
    /** The hub refused the save, so nothing is deployed. */
    onRefused: () => void;
}) {
    const { saving, opening, conflict } = texts;
    const save = async () => {
        const saved = await texts.save();
        onClose();

        return saved;
    };
    const reason = opening
        ? 'Your draft is still being opened.'
        : conflict
          ? 'The saved Compose file changed since your draft began. Look at both on the Compose tab first.'
          : null;

    const refused = ports.filter(({ severity }) => severity === 'error');

    return (
        <Dialog
            open={open}
            alert
            onClose={onClose}
            title="Your draft is not saved."
            description={
                blank
                    ? 'A deploy runs the saved file, and there is none yet.'
                    : 'A deploy runs the saved Compose file and environment, not what you typed since.'
            }
        >
            {/* It can be tried all the same: the port may be free by then. */}
            <div>
                {refused.length > 0 && <p className="text-sm">The draft would be saved, but not deployed:</p>}
                <PortFindings findings={refused} lineOf={() => null} onLine={() => {}} />
            </div>
            <Reason>
                {waits === 'asked'
                    ? "Checking the draft's ports…"
                    : waits === 'unanswered' &&
                      "The hub did not answer whether the draft's ports are free. It is asked again."}
            </Reason>
            <Reason>{reason}</Reason>
            <div className="flex flex-wrap justify-end gap-2">
                <Button type="button" variant="ghost" className="px-3.5" onClick={onClose}>
                    Cancel
                </Button>
                {!blank && (
                    <Button
                        type="button"
                        variant="ghost"
                        className="px-3.5"
                        disabled={saving}
                        onClick={() => {
                            onClose();
                            onDeploy();
                        }}
                    >
                        Deploy the saved file
                    </Button>
                )}
                <Button
                    type="button"
                    className="px-3.5"
                    data-autofocus
                    disabled={saving}
                    reason={reason}
                    onClick={() => void saveThenDeploy(save, onDeploy, onRefused)}
                >
                    {saving ? 'Saving…' : 'Save and deploy'}
                </Button>
            </div>
        </Dialog>
    );
}
