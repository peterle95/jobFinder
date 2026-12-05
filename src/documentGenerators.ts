import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';

/** The component that writes a CV or cover letter (ADR 0011). */
export type DocumentGenerator = 'algorithm' | 'opencode';
/** What a Document Generator accepts and needs; the backend decides them. */
export type GeneratorCapabilities = {
  documentLanguage: boolean;
  shortForm: boolean;
  preparedParagraphs: boolean;
  requiresOpencode: boolean;
  readsSelectedSources: boolean;
  explainsCvEvidence: boolean;
};
export type GeneratorInfo = { id: DocumentGenerator; provider: string; capabilities: GeneratorCapabilities };
export type GeneratorCatalogue = { defaultGenerator: DocumentGenerator; generators: GeneratorInfo[] };

// Wording only; what each generator can do comes from the backend.
export const generatorLabels: Record<DocumentGenerator, string> = { algorithm: 'Built-in (on this device)', opencode: 'OpenCode' };
export const generatorPrivacy: Record<DocumentGenerator, string> = {
  algorithm: 'Documents are composed on this device from your Primary CV. No career text leaves the machine.',
  opencode: 'OpenCode writes freely worded documents using its own provider configuration; jobFinder does not observe where OpenCode sends career text.',
};
/** How a generation Run names the generator that wrote it. */
export const generatorNames: Record<DocumentGenerator, string> = { algorithm: 'the built-in generator', opencode: 'OpenCode' };
export const generatorRunPrivacy: Record<DocumentGenerator, string> = {
  algorithm: 'Generated on this device by the built-in algorithm; no career text left the machine.',
  opencode: 'OpenCode uses its own provider configuration; the downstream recipient was not observed by jobFinder.',
};

/** The generator that recorded a Run with this provider. */
export const generatorForProvider = (generators: GeneratorInfo[] | null | undefined, provider: string | null | undefined) =>
  provider ? generators?.find(generator => generator.provider === provider) : undefined;

/** The Document Generators the backend offers: undefined while loading, null when they could not be read. */
export function useDocumentGenerators(desktop: boolean) {
  const [catalogue, setCatalogue] = useState<GeneratorCatalogue | null | undefined>(desktop ? undefined : null);
  useEffect(() => {
    if (!desktop) return;
    let current = true;
    invoke<GeneratorCatalogue>('document_generators').then(
      loaded => { if (current) setCatalogue(Array.isArray(loaded?.generators) ? loaded : null); },
      () => { if (current) setCatalogue(null); },
    );
    return () => { current = false; };
  }, [desktop]);
  return catalogue;
}
