import type { GeneratorCapabilities, GeneratorCatalogue, GeneratorInfo } from './documentGenerators';

// What the backend's document_generators command reports today; tests that
// check a capability rather than a generator build their own entries.
export const noCapabilities: GeneratorCapabilities = {
  documentLanguage: false, shortForm: false, preparedParagraphs: false, requiresOpencode: false, readsSelectedSources: false, explainsCvEvidence: false,
};
export const builtInGenerator: GeneratorInfo = { id: 'algorithm', provider: 'local',
  capabilities: { ...noCapabilities, documentLanguage: true, shortForm: true, preparedParagraphs: true, explainsCvEvidence: true } };
export const opencodeGenerator: GeneratorInfo = { id: 'opencode', provider: 'opencode',
  capabilities: { ...noCapabilities, requiresOpencode: true, readsSelectedSources: true } };
export const generatorCatalogue: GeneratorCatalogue = { defaultGenerator: 'algorithm', generators: [builtInGenerator, opencodeGenerator] };
