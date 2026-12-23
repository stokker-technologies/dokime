# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Template Declarations, Execution Contexts and Document Values."""

# === Imports === #

# Standard Library Imports

# Third Party Imports

# Local Imports
from harmos import plugin

from .. import _authoring, _evidence, _expressions, _parameters, _prompts, _rows, _values

# Type Checkers Recognize a Field Specifier by Import, Not by Assignment, and Then Report a Missing Value.
from .._parameters import Parameter as Parameter
from .._rows import Field as Field
from . import _captures, _context, _documents, _observers, _plots

# Type Checking Imports


# === Public Exports === #

Window = plugin.Window
Case = _authoring.Case
Check = _authoring.Check
Criterion = _authoring.Criterion
Prompt = _prompts.Prompt
PromptCancelled = _prompts.PromptCancelled
Record = _rows.Record
Step = _authoring.Step
Stream = _rows.Stream
TestTemplate = _authoring.TestTemplate
criterion = _authoring.criterion
materialize = _authoring.materialize
Observer = _authoring.Observer
step = _authoring.step
stream = _authoring.stream
Capture = _captures.Capture
CapturedArtifact = _captures.CapturedArtifact
CaptureGap = _captures.CaptureGap
CaptureGapReason = _captures.CaptureGapReason
CaptureResult = _captures.CaptureResult
Environment = _captures.Environment
Source = _captures.Source
BinaryObserver = _observers.BinaryObserver
Line = _observers.Line
LogMatch = _observers.LogMatch
TextObserver = _observers.TextObserver
Termination = _values.Termination
Context = _context.Context
RecordsQuery = _evidence.RecordsQuery
SamplesSelection = _evidence.SamplesSelection
SamplesQuery = _evidence.SamplesQuery
RecordRow = _values.RecordRow
SampleRow = _values.SampleRow
Statistics = _values.Statistics
Document = _documents.Document
Layout = _documents.Layout
Records = _documents.Records
Repeat = _documents.Repeat
Section = _documents.Section
Summary = _documents.Summary
Text = _documents.Text
Tile = _documents.Tile
Traceability = _documents.Traceability
File = _values.File
Parameters = _parameters.Parameters
UInt64 = _parameters.UInt64
Aggregate = _expressions.Aggregate
AxisScale = _plots.AxisScale
BarArrangement = _plots.BarArrangement
ColorScale = _plots.ColorScale
ContourRender = _plots.ContourRender
Expression = _expressions.Expression
FieldExpression = _expressions.FieldExpression
Plot = _plots.Plot
PlotStyle = _plots.PlotStyle
Reduction = _plots.Reduction
Trace = _plots.Trace
TraceAxis = _plots.TraceAxis
XyInterval = _plots.XyInterval
Bar = _plots.Bar
BoxPlot = _plots.BoxPlot
Contour = _plots.Contour
Filter = _expressions.Filter
GridAxisEntry = _plots.GridAxisEntry
GridHighlight = _plots.GridHighlight
ReferenceBand = _plots.ReferenceBand
ReferenceLine = _plots.ReferenceLine
FrequencySeries = _plots.FrequencySeries
Grid = _plots.Grid
GridChart = _plots.GridChart
HeatStrip = _plots.HeatStrip
Histogram = _plots.Histogram
Pie = _plots.Pie
TimeSeries = _plots.TimeSeries
Trajectory = _plots.Trajectory
Xy = _plots.Xy
field = _expressions.field

# === Constants === #

# === Types === #


# === Classes === #

# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
