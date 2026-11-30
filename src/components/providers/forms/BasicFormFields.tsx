import { useTranslation } from "react-i18next";
import { useState } from "react";
import type { ReactNode } from "react";
import {
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from "@/components/ui/form";
import { ImeSafeInput } from "@/components/ui/ime-safe-input";
import { Button } from "@/components/ui/button";
import { HoverTip } from "@/components/ui/hover-tip";
import { Loader2, TestTube2 } from "lucide-react";
import { FullScreenPanel } from "@/components/common/FullScreenPanel";
import { ProviderIconBox } from "@/components/ProviderIconBox";
import { IconPicker } from "@/components/IconPicker";
import { getIconMetadata } from "@/icons/extracted/metadata";
import { useWatch, type UseFormReturn } from "react-hook-form";
import type { ProviderFormData } from "@/lib/schemas/provider";
import {
  useGlobalProxyUrl,
  useGlobalProxyChaining,
  useTestOutboundProxy,
} from "@/hooks/useGlobalProxy";

/**
 * 必填标签：红色「*」画在伪元素里（不进标签文字），输入框另带 aria-required 给读屏。
 */
export const REQUIRED_LABEL =
  "after:ms-0.5 after:text-danger-text after:content-['*']";

interface BasicFormFieldsProps {
  form: UseFormReturn<ProviderFormData>;
  /** Slot to render content between icon and name fields */
  beforeNameSlot?: ReactNode;
}

export function BasicFormFields({
  form,
  beforeNameSlot,
}: BasicFormFieldsProps) {
  const { t } = useTranslation();
  const [iconDialogOpen, setIconDialogOpen] = useState(false);
  const { data: globalProxyUrl } = useGlobalProxyUrl();
  const { data: isChainingEnabled } = useGlobalProxyChaining();
  const testProxyMutation = useTestOutboundProxy();

  // useWatch 只让这里重渲染；form.watch 会让整张表单（ProviderForm）跟着每次按键重渲染
  const [currentIcon, currentIconColor, watchedName] = useWatch({
    control: form.control,
    name: ["icon", "iconColor", "name"],
  });
  const providerName = watchedName || "Provider";
  const effectiveIconColor =
    currentIconColor ||
    (currentIcon ? getIconMetadata(currentIcon)?.defaultColor : undefined);

  const handleIconSelect = (icon: string) => {
    const meta = getIconMetadata(icon);
    form.setValue("icon", icon);
    form.setValue("iconColor", meta?.defaultColor ?? "");
    // 单选：点了就是选好了，不用再找「完成」
    setIconDialogOpen(false);
  };

  const iconButton = (
    <>
      <HoverTip
        content={
          currentIcon
            ? t("providerIcon.clickToChange", {
                defaultValue: "点击更换图标",
              })
            : t("providerIcon.clickToSelect", {
                defaultValue: "点击选择图标",
              })
        }
      >
        <button
          type="button"
          onClick={() => setIconDialogOpen(true)}
          aria-label={t("providerIcon.change", { defaultValue: "更换图标" })}
          className="group shrink-0 rounded-[8px]"
        >
          <ProviderIconBox
            icon={currentIcon}
            name={providerName}
            color={effectiveIconColor}
            className="bg-surface transition-colors group-hover:bg-subtle"
          />
        </button>
      </HoverTip>
      <FullScreenPanel
        isOpen={iconDialogOpen}
        title={t("providerIcon.selectIcon", {
          defaultValue: "选择图标",
        })}
        onClose={() => setIconDialogOpen(false)}
      >
        <IconPicker
          value={currentIcon}
          onValueChange={handleIconSelect}
          color={effectiveIconColor}
          defaultName={watchedName ?? ""}
        />
      </FullScreenPanel>
    </>
  );

  return (
    <>
      {/* Slot for additional fields between icon and name */}
      {beforeNameSlot}

      {/* 基础信息 - 网格布局 */}
      <div className="grid grid-cols-2 gap-4">
        <FormField
          control={form.control}
          name="name"
          render={({ field }) => (
            <FormItem>
              <FormLabel className={REQUIRED_LABEL}>
                {t("provider.name")}
              </FormLabel>
              <div className="flex items-center gap-2">
                {iconButton}
                <FormControl>
                  <ImeSafeInput
                    ref={field.ref}
                    name={field.name}
                    value={field.value ?? ""}
                    onValueChange={field.onChange}
                    onBlur={field.onBlur}
                    disabled={field.disabled}
                    placeholder={t("provider.namePlaceholder")}
                    aria-required="true"
                  />
                </FormControl>
              </div>
              <FormMessage />
            </FormItem>
          )}
        />

        <FormField
          control={form.control}
          name="notes"
          render={({ field }) => (
            <FormItem>
              <FormLabel>{t("provider.notes")}</FormLabel>
              <FormControl>
                <ImeSafeInput
                  ref={field.ref}
                  name={field.name}
                  value={field.value ?? ""}
                  onValueChange={field.onChange}
                  onBlur={field.onBlur}
                  disabled={field.disabled}
                  placeholder={t("provider.notesPlaceholder")}
                />
              </FormControl>
              <FormMessage />
            </FormItem>
          )}
        />
      </div>

      <FormField
        control={form.control}
        name="websiteUrl"
        render={({ field }) => (
          <FormItem>
            <FormLabel>{t("provider.websiteUrl")}</FormLabel>
            <FormControl>
              <ImeSafeInput
                ref={field.ref}
                name={field.name}
                value={field.value ?? ""}
                onValueChange={field.onChange}
                onBlur={field.onBlur}
                disabled={field.disabled}
                placeholder={t("providerForm.websiteUrlPlaceholder")}
              />
            </FormControl>
            <FormMessage />
          </FormItem>
        )}
      />

      <FormField
        control={form.control}
        name="outboundProxyUrl"
        render={({ field }) => (
          <FormItem>
            <div className="flex items-center justify-between">
              <FormLabel>
                {t("provider.outboundProxyUrl", {
                  defaultValue: "单独出站代理",
                })}
              </FormLabel>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={!field.value?.trim() || testProxyMutation.isPending}
                onClick={async () => {
                  if (field.value?.trim()) {
                    await testProxyMutation.mutateAsync({
                      proxyUrl: field.value.trim(),
                      frontProxy:
                        isChainingEnabled && globalProxyUrl
                          ? globalProxyUrl
                          : null,
                    });
                  }
                }}
                className="h-6 px-2 text-xs text-muted-foreground hover:text-foreground"
              >
                {testProxyMutation.isPending ? (
                  <Loader2 className="h-3.5 w-3.5 mr-1 animate-spin" />
                ) : (
                  <TestTube2 className="h-3.5 w-3.5 mr-1" />
                )}
                {t("settings.globalProxy.test", { defaultValue: "测试连接" })}
              </Button>
            </div>
            <FormControl>
              <ImeSafeInput
                ref={field.ref}
                name={field.name}
                value={field.value ?? ""}
                onValueChange={field.onChange}
                onBlur={field.onBlur}
                disabled={field.disabled}
                placeholder="http://127.0.0.1:7890 / socks5://127.0.0.1:1080"
              />
            </FormControl>
            <p className="text-xs text-muted-foreground">
              {t("provider.outboundProxyHint", {
                defaultValue:
                  "为此供应商配置单独的出站代理，支持 HTTP 和 SOCKS5。留空则使用全局出站代理或直连。",
              })}
            </p>
            <FormMessage />
          </FormItem>
        )}
      />
    </>
  );
}
