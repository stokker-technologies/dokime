/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using Dokime.Templates;
using Dokime;
using Dokime.Documents;
using Google.Protobuf;

var input = Expressions.Field("scan", "temperature");
var sampled = input.At("status");
var bounded = sampled.WithinS(0.5);
var sampledRoundtrip = DataExpression.Parser.ParseFrom(bounded.ToByteArray());
if (sampled.Transform.At.HasWithinS || sampledRoundtrip.Transform.At.WithinS != 0.5 ||
    sampledRoundtrip.Transform.At.RecordType != "status" || !sampled.Detail("event").Transform.Input.Equals(sampled))
  throw new InvalidOperationException("Telemetry at Record: Preserve the Record and Optional Tolerance");
var band = new ReferenceBand { Center = new DataExpression { Parameter = "target" }, Tolerance = new DataExpression { Parameter = "tolerance" } };
var surface = new Contour
{
  Label = "Temperature Map",
  Id = "temperature.map",
  X = Expressions.Field("scan", "position_x"),
  Traces = [new Dokime.Documents.Trace(Expressions.Field("scan", "position_y")) { Z = input.Scale(2).Offset(-1) }],
  Reduction = Reduction.Mean,
  Render = ContourRender.Bands,
  ReferenceBands = [band],
};
var section = new Dokime.Documents.Section("Map") { Cards = [surface] };
Dokime.Document document = new Dokime.Documents.Document("Scan") { Sections = [section] };
input.Stream.Field = "changed";
var decoded = Dokime.Document.Parser.ParseFrom(document.ToByteArray());
if (decoded.Metadata.Identifier != "scan" || decoded.Sections[0].Metadata.Identifier != "map" ||
    decoded.Sections[0].Cards[0].Plot.Metadata.Identifier != "temperature.map" ||
    decoded.Sections[0].Cards[0].Plot.Traces.Count != 1 ||
    decoded.Sections[0].Cards[0].Plot.Traces[0].Y.Stream.Field != "position_y" ||
    decoded.Sections[0].Cards[0].Plot.Traces[0].Z.Transform.Input.Transform.Input.Stream.Field != "temperature" ||
    decoded.Sections[0].Cards[0].Plot.Render != ContourRender.Bands ||
    decoded.Sections[0].Cards[0].Plot.ReferenceBands[0].Tolerance.Parameter != "tolerance")
  throw new InvalidOperationException("canonical contour operands were not copied");

var playback = new Grid(Expressions.Field("scan", "row"), Expressions.Field("scan", "column"), Expressions.Field("scan", "timestamp"))
{
  Rows = [new GridAxisEntry { Key = "sensor", Label = "Sensor" }],
  Columns = [new GridAxisEntry { Key = "site", Label = "Site" }],
};
Dokime.Plot grid = new Dokime.Documents.GridChart { Traces = [new(Expressions.Field("scan", "value"))], Grid = playback, Reduction = Reduction.Max };
if (grid.Grid.Frame.Stream.Field != "timestamp" || grid.Reduction != Reduction.Max || grid.Metadata.Label != "value")
  throw new InvalidOperationException("canonical grid bindings differ");
var voltage = Parameters.Number("voltage", "Voltage").WithUnit("V").WithDefault(230.0).Range(0.0, 300.0);
var count = Parameters.Count("samples", "Samples").WithDefault(ulong.MaxValue);
var flag = Parameters.Flag("enabled", "Enabled").WithDefault(true);
var sweep = Parameters.Sweep("load", "Load", new[] { 80.0, 100.0 });
var ladder = Parameters.Numbers("steps", "Steps", new[] { 10.0, 20.0 }).Items(1, 8);
var decodedParameter = Parameter.Parser.ParseFrom(voltage.ToByteArray());
if (decodedParameter.Min != 0.0 || decodedParameter.Max != 300.0 || decodedParameter.Expression.Literal.Number != 230.0 ||
    count.Expression.Literal.UnsignedInteger != ulong.MaxValue || !flag.Expression.Literal.Boolean ||
    !sweep.Expansion.Cartesian || sweep.Expression.Array.Values.Count != 2 ||
    ladder.Expression.Literal.List.Values[1].Number != 20.0 || ladder.MinItems != 1 || ladder.MaxItems != 8)
  throw new InvalidOperationException("Parameter Builders: Restore Types, Expansion and Bounds");
var line = new TimeSeries { Label = "Voltage", Id = "voltage", Unit = "V", Columns = 6, Traces = [new(Expressions.Field("samples", "voltage"))] };
var cards = new Dokime.Documents.Section("Values") { Cards = [line, new Records { Id = "records" }] }.ToMessage().Cards;
if (cards[0].Plot.Traces.Count != 1 || cards[0].Layout.Columns != 6 || cards[0].Metadata.Identifier != "voltage" ||
    cards[1].Evidence != EvidenceCard.Records || cards[1].Metadata.Identifier != "records")
  throw new InvalidOperationException("Cards: Preserve Their Owned Plot, Layout and Evidence Kind");
voltage.Range();
ladder.Items();
if (voltage.HasMin || voltage.HasMax || ladder.HasMinItems || ladder.HasMaxItems)
  throw new InvalidOperationException("Parameter Builders: Clear Unbounded Fields");

var cells = new HeatStrip { Traces = [new(Expressions.Field("scan", "value"))], Cells = Expressions.Field("scan", "cell"), Facet = Expressions.Field("scan", "facet") };
if (cells.ToMessage().Reduction != Reduction.Last)
  throw new InvalidOperationException("Heat Strip: Preserve the Default Reducer");
foreach (var reduction in new[] { Reduction.Last, Reduction.Max, Reduction.Mean, Reduction.Count })
{
  var roundtrip = Dokime.Plot.Parser.ParseFrom((cells with
  {
    Reduction = reduction
  }).ToMessage().ToByteArray());
  if (roundtrip.Kind != PlotKind.HeatStrip || roundtrip.Cell.Stream.Field != "cell" ||
      roundtrip.Facet.Stream.Field != "facet" || roundtrip.Reduction != reduction || roundtrip.Traces.Count != 1)
    throw new InvalidOperationException("Heat Strip: Preserve the Serialized Bindings and Reducer");
}

Console.WriteLine("6 builder tests passed");
