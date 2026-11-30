package resolver

// The diagnostic factories and messages of the emulated compiler plugins' checkers, merged into
// the generated tables: KtErrorsNoArg and KtDefaultErrorMessagesNoArg of kotlinc 2.4.21's no-arg
// plugin (plugins/noarg/noarg.k2; Kotlin project, Apache License 2.0). The plugin sources are not
// vendored (third_party/kotlin): the messages follow the 2.4.21 sources, without test data to
// compare with.

import "sort"

var pluginFactories = []Factory{
	{Name: "NOARG_ON_INNER_CLASS_ERROR", Severity: FactoryError, Positioning: Positioning{Kind: PositionStrategy, Strategy: StrategyDeclarationName}},
	{Name: "NOARG_ON_LOCAL_CLASS_ERROR", Severity: FactoryError, Positioning: Positioning{Kind: PositionStrategy, Strategy: StrategyDeclarationName}},
	{Name: "NO_NOARG_CONSTRUCTOR_IN_SUPERCLASS", Severity: FactoryError, Positioning: Positioning{Kind: PositionStrategy, Strategy: StrategyDeclarationName}},
}

var pluginMessages = []messageEntry{
	{"NOARG_ON_INNER_CLASS_ERROR", "Noarg constructor generation is not possible for inner classes.", []string{}},
	{"NOARG_ON_LOCAL_CLASS_ERROR", "Noarg constructor generation is not possible for local classes.", []string{}},
	{"NO_NOARG_CONSTRUCTOR_IN_SUPERCLASS", "Zero-argument constructor was not found in the superclass.", []string{}},
}

func init() {
	factories = append(factories, pluginFactories...)
	sort.Slice(factories, func(i, j int) bool { return factories[i].Name < factories[j].Name })
	messageTable = append(messageTable, pluginMessages...)
	sort.Slice(messageTable, func(i, j int) bool { return messageTable[i].factory < messageTable[j].factory })
}
